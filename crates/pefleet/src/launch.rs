//! Creating the worker of a goal if there is none, and giving it the current step.

use std::path::{Path, PathBuf};
use std::slice;
use std::time::Duration;

use pefleet_kernel::json::{get, items, text};
use pefleet_kernel::{Event, Fact, Goal, Queue, Stamp};
use serde_json::{Value, json};

use crate::chain::{Chain, Halt, contain, goal_in};
use crate::drivers::delivery::{self, Checkout, NotStarted};
use crate::drivers::{
    self, Build, Harness, NoAnswer, Opening, Permit, Place, Predecessor, Presence, Probe, Reached,
    StartError, Terminal, WorkspaceSpec,
};
use crate::engine::Engine;
use crate::facts::{self, Handle};
use crate::request::Requests;
use crate::settings::Settings;

impl Engine {
    /// A launch that cannot go on parks the goal, or gives up the errand that it was for. Only a crash leaves it in
    /// `launching`, where no round would look at it again, so it is parked here. If the queue cannot be used, the launch waits (see
    /// [`Engine::ask`]). When it gives that up, parking would fail too, and the next daemon does it.
    ///
    /// If this process has to end, a step also waits for the next daemon. An errand does not, because nobody could
    /// approve the gate until then.
    ///
    /// A start that may work in a moment leaves the goal in `launching` too, with a record that a later round goes by.
    pub fn launch(&self, queue: Queue, id: &str) -> Chain<Queue> {
        let for_errand = queue.goal(id).is_some_and(Goal::errand_launching);
        let result = contain(|| self.launch_goal(queue, id));
        if let Err(Halt::Crash(_) | Halt::Refused(_)) = result {
            self.end(&format!("{id}: parking it after the launch"), self.park(id));
        }
        if for_errand && matches!(result, Err(Halt::Stopped)) {
            self.end(&format!("{id}: giving up its errand"), self.put_off(id));
        }
        result
    }

    /// Ask in the middle of a launch, before the prompt is sent. After a no, or if this process is told to end while it
    /// waits for the answer, the goal waits for the next daemon.
    pub fn need_own_home_to_launch(&self, id: &str) -> Chain<()> {
        let answer = self.need_own_home();
        if answer.is_err() {
            self.end(&format!("{id}: putting off the launch"), self.put_off(id));
        }
        answer
    }

    pub(crate) fn put_off(&self, id: &str) -> Chain<Queue> {
        let queue = self.read_goal_at_last(id)?;
        let Some(seen) = launching(&queue, id) else {
            return Ok(queue);
        };
        self.answer(queue, id, &|_| Event::LaunchPutOff {
            goal: id.into(),
            seen: seen.clone(),
        })
    }

    fn park(&self, id: &str) -> Chain<Queue> {
        let queue = self.read_goal_at_last(id)?;
        let Some(seen) = launching(&queue, id) else {
            return Ok(queue);
        };
        self.failed(queue, id, &seen, "the launch crashed")
    }

    fn failed(&self, queue: Queue, id: &str, seen: &Stamp, reason: &str) -> Chain<Queue> {
        let failure = Failed::for_good(reason);
        self.not_launched(queue, id, seen, &failure)
    }

    fn not_launched(&self, queue: Queue, id: &str, seen: &Stamp, how: &Failed) -> Chain<Queue> {
        self.answer(queue, id, &|_| Event::LaunchFailed {
            goal: id.into(),
            seen: seen.clone(),
            reason: how.why.clone(),
            may_pass: how.may_pass,
        })
    }

    fn launch_goal(&self, mut queue: Queue, id: &str) -> Chain<Queue> {
        let goal = goal_in(&queue, id)?;
        let mut seen = goal.stamp();
        if goal.get("requires_worktree") == true && !self.settings.kernel.worktree {
            return self.failed(queue, id, &seen, "this goal requires worktrees");
        }
        let cwd = goal.text("cwd").map(PathBuf::from);
        let cwd = cwd.unwrap_or_else(|| self.settings.cwd.clone());
        if !cwd.is_dir() {
            let why = format!("the working directory does not exist: {}", cwd.display());
            return self.failed(queue, id, &seen, &why);
        }
        // Also if somebody has written the goal into the queue by hand
        if let Err(why) = self.need_inside(goal, &cwd) {
            return self.failed(queue, id, &seen, &why);
        }
        // Before the worktree and its setup, which can take long
        if let Some(why) = facts::without_terminal(&self.settings, goal) {
            return self.failed(queue, id, &seen, &why);
        }
        let first = goal.failed_start();
        match facts::presence(&self.settings, goal) {
            Presence::Alive { .. } => match facts::intruder(&self.settings, goal) {
                Ok(None) => {
                    let handle = Handle::of(goal);
                    let name = &handle.name;
                    self.log(&format!("INFO {id}: reusing the existing agent {name}"));
                    // It has come after its start had failed, and can be at its beginning.
                    if first.is_some()
                        && let Some(terminal) = facts::terminal(&self.settings, goal)
                        && let Err(error) = terminal.wait_for_input(&handle.worker())
                    {
                        return self.failed(queue, id, &seen, &error.why());
                    }
                }
                Ok(Some(why)) => {
                    let why = facts::then_continue(&self.settings, goal, &why);
                    return self.failed(queue, id, &seen, &why);
                }
                Err(NoAnswer) => return self.failed(queue, id, &seen, facts::NO_ANSWER),
            },
            // There may be a worker, and a second one must not start beside it.
            Presence::NoAnswer => {
                let why = match first {
                    Some(_) => drivers::may_run_after(facts::NO_ANSWER),
                    None => facts::NO_ANSWER.into(),
                };
                return self.failed(queue, id, &seen, &why);
            }
            Presence::Gone => match self.new_worker(queue, id, &mut seen, cwd)? {
                (next, None) => queue = next,
                (next, Some(how)) => return self.not_launched(next, id, &seen, &how),
            },
        }
        self.answer(queue, id, &|known| Event::Launched {
            goal: id.into(),
            seen: seen.clone(),
            token: known.token.clone(),
        })
    }

    /// Fails if the goal would leave the sandbox, if there is one.
    fn need_inside(&self, goal: &Goal, cwd: &Path) -> Result<(), String> {
        let settings = &self.settings;
        let Some(sandbox) = settings.sandbox() else {
            return Ok(());
        };
        sandbox.need("the directory of the goal", cwd)?;
        for key in ["worktree", "workdir"] {
            if let Some(dir) = goal.text(key) {
                sandbox.need(&format!("the {key} of the goal"), &settings.cwd.join(dir))?;
            }
        }
        settings.need_repository_inside(&settings.git_for_questions(), cwd)
    }

    /// Prepare the place of a worker and start it. Returns the reason if that does not work.
    fn new_worker(
        &self,
        mut queue: Queue,
        id: &str,
        seen: &mut Stamp,
        cwd: PathBuf,
    ) -> Chain<(Queue, Option<Failed>)> {
        let settings = &self.settings;
        let spec = spec(settings, &queue, goal_in(&queue, id)?, cwd);
        let workspace = settings.workspace();
        let prepared = self.hear(id, &mut queue, seen, |tell| workspace.prepare(&spec, tell))?;
        let prepared = match prepared {
            Ok(prepared) => prepared,
            // It may have been cut off, which says nothing about the goal.
            Err(_) if settings.stopped() => return Err(Halt::Stopped),
            Err(why) => return Ok((queue, Some(Failed::for_good(&why)))),
        };
        if let Some(made) = &prepared.worktree {
            let fact = Fact::Worktree {
                worktree: shown(&made.path),
                branch: made.branch.clone(),
                repo: shown(&made.repo),
                fresh: made.fresh,
            };
            queue = self.learn(id, seen, fact)?;
            let (next, failure) = self.set_up(queue, id, seen, &prepared.dir)?;
            queue = next;
            if let Some(why) = failure {
                return Ok((queue, Some(Failed::for_good(&why))));
            }
        }
        let backend = facts::backend(settings, goal_in(&queue, id)?).to_string();
        let Some(terminal) = settings.terminal(&backend) else {
            let why = format!("there is no terminal called {backend}");
            return Ok((queue, Some(Failed::for_good(&why))));
        };
        let workdir = shown(&prepared.dir);
        // Kept, so that another setting later does not change the agent of a worker that exists
        let agent_kind = settings.agent_kind_of(goal_in(&queue, id)?);
        let fact = Fact::Place {
            workdir,
            backend,
            agent_kind,
        };
        queue = self.learn(id, seen, fact)?;

        // The setup can take long, and the arguments of the agent are in the queue.
        self.need_own_home_to_launch(id)?;
        let harness = settings.harness_for(goal_in(&queue, id)?);
        let build = harness.build();
        let label = format!("pefleet:{id}");
        let goal = goal_in(&queue, id)?;
        let old = Handle::of(goal);
        // Otherwise a person would have to allow the card or the notes first, and the goal would stop there.
        let git = settings.git_for_questions();
        let requests = Requests {
            settings,
            git: &git,
        };
        let launch = |allowed: &[Permit]| {
            let own_args = goal.text("agent_args");
            harness.launch(own_args, allowed)
        };
        // Without a permission, a goal may stop at a dialog. With one that the terminal cannot pass on, it would not start.
        let commands = requests.card_commands().into_iter();
        let mut allowed: Vec<Permit> = commands.map(Permit::Command).collect();
        allowed.extend(requests.notes_files(goal).into_iter().map(Permit::File));
        allowed.retain(|permit| {
            let refused = terminal.refuses(&launch(slice::from_ref(permit)));
            refused.is_none()
        });
        let opening = Opening {
            label: &label,
            dir: &prepared.dir,
            old: old.worker(),
            launch: &launch(&allowed),
        };
        let checkout = prepared.worktree.as_ref().map(|made| Checkout {
            repo: &made.repo,
            worktree: &made.path,
        });
        let pace = self.pace();
        let is_first = goal_in(&queue, id)?.failed_start().is_none();
        let launched = self.hear(id, &mut queue, seen, |tell| {
            let checkout = checkout.as_ref();
            match is_first {
                true => delivery::launch(&*terminal, &opening, checkout, &pace, tell),
                // The first agent may have come after all.
                false => delivery::launch_again(&*terminal, &opening, checkout, &pace, tell),
            }
        })?;
        let (failure, unused) = match launched {
            Ok(_) => (None, None),
            Err(NotStarted { error, place }) => {
                let may_pass = is_first && self.may_pass(&*harness, &error, build.as_ref());
                // Without another attempt, the goal is parked, and the next launch would open another place.
                let unused = place.filter(|_| !may_pass && error.left_nothing());
                let may_run = error.may_run();
                let asked = match error {
                    // The agent stays at its question, so its place is not closed.
                    StartError::Final(_) => {
                        self.question_at_start(&queue, id, &*terminal, &*harness)?
                    }
                    _ => None,
                };
                let why = asked.unwrap_or_else(|| error.why());
                let why = match (may_run, may_pass) {
                    // A person who takes the goal back now would get a second agent beside it.
                    (true, true) => format!("{why} (the agent may still be coming)"),
                    (true, false) => drivers::may_run_after(&why),
                    (false, _) => why,
                };
                (Some(Failed { why, may_pass }), unused)
            }
        };
        let closed = match unused {
            Some(place) => self.close_unused(&mut queue, id, seen, &place)?,
            None => false,
        };
        // Also after a failure: then a person may have to answer a dialog there.
        let place = Handle::of(goal_in(&queue, id)?).place;
        if let Some(command) = terminal.how_to_look(&place).filter(|_| !closed) {
            self.log(&format!("INFO {id}: to look at the worker: {command}"));
        }
        Ok((queue, failure))
    }

    /// What the agent of a goal that did not start asks on its screen, with what a person does about it, if its kind of agent
    /// is known to ask that. Nothing else would tell them that one answer is all that is missing.
    fn question_at_start(
        &self,
        queue: &Queue,
        id: &str,
        terminal: &dyn Terminal,
        harness: &dyn Harness,
    ) -> Chain<Option<String>> {
        let handle = Handle::of(goal_in(queue, id)?);
        let screen = terminal.read(&handle.worker()).unwrap_or_default();
        let Some(asked) = harness.question_at_start(&screen) else {
            return Ok(None);
        };
        let there = match terminal.how_to_look(&handle.place) {
            Some(command) => format!("the worker's terminal ({command})"),
            // Herdr and Rex show it by this name.
            None => format!("the worker's terminal, pefleet:{id}"),
        };
        Ok(Some(format!(
            "{asked}. If you trust it, say so in {there}, and then use continue"
        )))
    }

    /// Close the place in which the agent of a goal did not start, before the goal is parked. Nothing runs there, and
    /// `continue` would open another one beside it. The goal is still launching, so nobody else acts on it. A place that
    /// the queue does not name stays, as does one in which somebody else is at work. Tells whether it is gone.
    ///
    /// The other attempt can have used the place of the first one, or of the worker before, whose agent has ended. That
    /// one is pefleet's too, and nothing runs in it any more.
    fn close_unused(
        &self,
        queue: &mut Queue,
        id: &str,
        seen: &mut Stamp,
        place: &Place,
    ) -> Chain<bool> {
        let goal = goal_in(queue, id)?;
        let Some(workspace) = place.workspace.as_deref().filter(|name| !name.is_empty()) else {
            return Ok(false);
        };
        if goal.text("workspace") != Some(workspace) {
            return Ok(false);
        }
        match self.close(goal, workspace) {
            Ok(true) => {
                let text = format!(
                    "INFO {id}: closed the place {workspace}, because its agent did not start"
                );
                self.log(&text);
            }
            // It is gone already.
            Ok(false) => {}
            Err(why) => {
                self.log(&format!(
                    "INFO {id}: its place {workspace} stays open: {why}"
                ));
                return Ok(false);
            }
        }
        let workspace = workspace.into();
        *queue = self.learn(id, seen, Fact::Closed { workspace })?;
        Ok(true)
    }

    /// Can the same start work in a moment? `build` is the program of the agent from before.
    fn may_pass(&self, harness: &dyn Harness, error: &StartError, build: Option<&Build>) -> bool {
        match error {
            StartError::Passing { .. } => true,
            StartError::Ended { .. } => {
                let probe = Probe {
                    scratch: &self.settings.home,
                    limit: Duration::from_secs(10),
                    stop: self.settings.stop,
                };
                harness.is_in_flux(build, &probe)
            }
            StartError::Retry(_) | StartError::Final(_) => false,
        }
    }

    /// Let a driver work, and write down each fact at the moment it becomes true, so that a crash later does
    /// not lose it. The driver cannot be told to end in between. If somebody else has changed the goal
    /// meanwhile, the rest of its facts are still written.
    fn hear<T, E>(
        &self,
        id: &str,
        queue: &mut Queue,
        seen: &mut Stamp,
        work: impl FnOnce(drivers::Tell) -> Result<T, E>,
    ) -> Chain<Result<T, E>> {
        let mut halt = None;
        let result = work(&mut |fact| {
            let fact = match fact {
                drivers::Fact::Log(level, text) => return self.note(id, level, &text),
                drivers::Fact::Place(place) => Fact::Opened {
                    pane: place.pane.unwrap_or_default(),
                    workspace: json!(place.workspace),
                },
                drivers::Fact::Base { commit, label } => Fact::Base {
                    commit,
                    from: label,
                },
                drivers::Fact::Target(target) => Fact::Target(target),
                drivers::Fact::Copied { paths, skipped } => Fact::Copied {
                    copied: paths,
                    skipped: skipped
                        .iter()
                        .map(|(path, why)| json!({"path": path, "reason": why}))
                        .collect(),
                },
            };
            match self.learn(id, seen, fact) {
                Ok(next) => *queue = next,
                Err(why) => halt = halt.take().or(Some(why)),
            }
        });
        match halt {
            Some(halt) => Err(halt),
            None => Ok(result),
        }
    }
}

/// Why a worker did not start
struct Failed {
    why: String,
    /// Can the same start work in a moment?
    may_pass: bool,
}

impl Failed {
    fn for_good(why: &str) -> Self {
        Failed {
            why: why.into(),
            may_pass: false,
        }
    }
}

/// Why the agent of a goal cannot run in its terminal, if that is known before the launch
pub fn refusal(settings: &Settings, goal: &Goal) -> Option<String> {
    let terminal = settings.terminal(facts::backend(settings, goal))?;
    let launch = settings
        .harness_for(goal)
        .launch(goal.text("agent_args"), &[]);
    let why = terminal.refuses(&launch)?;
    Some(format!("{}: {why}", goal.id()))
}

/// The stamp of a goal whose worker is being started, for a step or for an errand
fn launching(queue: &Queue, id: &str) -> Option<Stamp> {
    let goal = queue.goal(id)?;
    goal.is_launching().then(|| goal.stamp())
}

fn shown(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub(crate) fn branch_of(settings: &Settings, goal: Option<&Goal>, id: &str) -> String {
    let own = goal.and_then(|goal| goal.text("branch"));
    own.map_or_else(
        || format!("{}{id}", settings.kernel.branch_prefix),
        String::from,
    )
}

/// What the place of a goal is made from
pub(crate) fn spec(settings: &Settings, queue: &Queue, goal: &Goal, cwd: PathBuf) -> WorkspaceSpec {
    let text_of = |key| goal.text(key).map(String::from);
    let strings = |value: &Value| items(value).iter().map(text).collect::<Vec<String>>();
    let after = strings(goal.get("after"));
    let after = after.iter().map(|dependency| {
        let (id, step) = match dependency.split_once('@') {
            Some((id, step)) => (id, Some(step)),
            None => (dependency.as_str(), None),
        };
        let other = queue.goal(id);
        let reached = other.zip(step).and_then(|(other, step)| {
            let commit = get(get(other.get("reached"), step), "commit").as_str()?;
            Some(Reached {
                step: step.into(),
                commit: commit.into(),
            })
        });
        Predecessor {
            branch: branch_of(settings, other, id),
            reached: reached.filter(|reached| !reached.commit.is_empty()),
        }
    });
    WorkspaceSpec {
        id: goal.id().into(),
        cwd,
        branch: branch_of(settings, Some(goal), goal.id()),
        recorded: goal.text("worktree").map(PathBuf::from),
        may_stray: goal.may_stray(),
        other_branches: goal.other_branches().collect(),
        adopted: !goal.get("adopted").is_null(),
        existing_branch: !goal.get("pull_request").is_null(),
        base: text_of("base"),
        base_known: goal.text("base_commit").is_some(),
        after: after.collect(),
        target: goal.get("target").as_str().map(String::from),
        copy: strings(goal.get("copy")),
    }
}
