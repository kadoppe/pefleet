//! Creating the worker of a goal if there is none, and giving it the current step.

use std::path::{Path, PathBuf};
use std::time::Duration;

use pefleet_kernel::json::{get, items, text};
use pefleet_kernel::text::one_line;
use pefleet_kernel::{Event, Fact, Goal, Queue, Stamp};
use serde_json::{Value, json};

use crate::chain::{Chain, Halt, contain, goal_in, overtaken};
use crate::drivers::delivery::{self, Checkout};
use crate::drivers::{
    self, Build, Harness, NoAnswer, Opening, Predecessor, Presence, Probe, Reached, StartError,
    WorkspaceSpec,
};
use crate::engine::Engine;
use crate::facts::{self, Handle};
use crate::settings::Settings;

impl Engine {
    /// A launch that cannot go on parks the goal, or gives up the errand that it was for. Only a crash leaves it in
    /// `launching`, where no round would look at it again, so it is parked here. If the queue cannot be used, the launch waits (see
    /// [`Engine::ask`]). When it gives that up, parking would fail too, and the next daemon does it.
    ///
    /// If this process has to end, a step also waits for the next daemon. An errand does not, because nobody could
    /// approve the gate until then.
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

    fn put_off(&self, id: &str) -> Chain<Queue> {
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
        self.answer(queue, id, &|_| Event::LaunchFailed {
            goal: id.into(),
            seen: seen.clone(),
            reason: reason.into(),
        })
    }

    fn launch_goal(&self, mut queue: Queue, id: &str) -> Chain<Queue> {
        let goal = goal_in(&queue, id)?;
        let mut seen = goal.stamp();
        let cwd = goal.text("cwd").map(PathBuf::from);
        let cwd = cwd.unwrap_or_else(|| self.settings.cwd.clone());
        if !cwd.is_dir() {
            let why = format!("the working directory does not exist: {}", cwd.display());
            return self.failed(queue, id, &seen, &why);
        }
        // Before the worktree and its setup, which can take long
        if let Some(why) = facts::without_terminal(&self.settings, goal) {
            return self.failed(queue, id, &seen, &why);
        }
        match facts::presence(&self.settings, goal) {
            Presence::Alive { .. } => match facts::intruder(&self.settings, goal) {
                Ok(None) => {
                    let name = Handle::of(goal).name;
                    self.log(&format!("INFO {id}: reusing the existing agent {name}"));
                }
                Ok(Some(why)) => {
                    let why = facts::then_continue(&self.settings, goal, &why);
                    return self.failed(queue, id, &seen, &why);
                }
                Err(NoAnswer) => return self.failed(queue, id, &seen, facts::NO_ANSWER),
            },
            // There may be a worker, and a second one must not start beside it.
            Presence::NoAnswer => return self.failed(queue, id, &seen, facts::NO_ANSWER),
            Presence::Gone => match self.new_worker(queue, id, &mut seen, cwd)? {
                (next, None) => queue = next,
                (next, Some(why)) => return self.failed(next, id, &seen, &why),
            },
        }
        self.answer(queue, id, &|known| Event::Launched {
            goal: id.into(),
            seen: seen.clone(),
            token: known.token.clone(),
        })
    }

    /// Prepare the place of a worker and start it. Returns the reason if that does not work.
    fn new_worker(
        &self,
        mut queue: Queue,
        id: &str,
        seen: &mut Stamp,
        cwd: PathBuf,
    ) -> Chain<(Queue, Option<String>)> {
        let settings = &self.settings;
        let spec = spec(settings, &queue, goal_in(&queue, id)?, cwd);
        let workspace = settings.workspace();
        let prepared = self.hear(id, &mut queue, seen, |tell| workspace.prepare(&spec, tell))?;
        let prepared = match prepared {
            Ok(prepared) => prepared,
            // It may have been cut off, which says nothing about the goal.
            Err(_) if settings.stopped() => return Err(Halt::Stopped),
            Err(why) => return Ok((queue, Some(why))),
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
            if failure.is_some() {
                return Ok((queue, failure));
            }
        }
        let backend = facts::backend(settings, goal_in(&queue, id)?).to_string();
        let Some(terminal) = settings.terminal(&backend) else {
            let why = format!("there is no terminal called {backend}");
            return Ok((queue, Some(why)));
        };
        let workdir = shown(&prepared.dir);
        queue = self.learn(id, seen, Fact::Place { workdir, backend })?;

        // The setup can take long, and the arguments of the agent are in the queue.
        self.need_own_home_to_launch(id)?;
        let harness = settings.harness();
        let build = harness.build();
        let label = format!("pefleet:{id}");
        let launch = harness.launch(goal_in(&queue, id)?.text("agent_args"));
        let old = Handle::of(goal_in(&queue, id)?);
        let opening = Opening {
            label: &label,
            dir: &prepared.dir,
            old: old.worker(),
            launch: &launch,
        };
        let checkout = prepared.worktree.as_ref().map(|made| Checkout {
            repo: &made.repo,
            worktree: &made.path,
        });
        let pace = self.pace();
        let mut launched = self.hear(id, &mut queue, seen, |tell| {
            delivery::launch(&*terminal, &opening, checkout.as_ref(), &pace, tell)
        })?;
        if let Err(error) = &launched
            && self.may_pass(error, build.as_ref())
        {
            let why = error.clone().why();
            let may_run = matches!(error, StartError::Passing { may_run: true, .. });
            match self.wait_to_start_again(id, seen, &why) {
                // The next launch would not know that an agent may be there, so a person has to look.
                Err(Halt::Stopped) if may_run => {
                    return Ok((queue, Some(drivers::may_run_after(&why))));
                }
                Err(Halt::Stopped) => {
                    self.end(&format!("{id}: putting off the launch"), self.put_off(id));
                    return Err(Halt::Stopped);
                }
                waited => waited?,
            }
            let goal = goal_in(&queue, id)?;
            // Somebody else's agent can have come by the name meanwhile.
            if let Ok(Some(why)) = facts::intruder(settings, goal) {
                let why = facts::then_continue(settings, goal, &why);
                return Ok((queue, Some(why)));
            }
            let old = Handle::of(goal);
            let opening = Opening {
                old: old.worker(),
                ..opening
            };
            let again = self.hear(id, &mut queue, seen, |tell| {
                let checkout = checkout.as_ref();
                delivery::launch_again(&*terminal, &opening, checkout, &pace, tell).ok_or(())
            })?;
            match again {
                Ok(again) => launched = again,
                Err(()) => {
                    self.log(&format!(
                        "INFO {id}: no other attempt, because nobody can tell that no agent runs there"
                    ));
                    launched = Err(StartError::Final(drivers::may_run_after(&why)));
                }
            }
        }
        // Also after a failure: then a person may have to answer a dialog there.
        let place = Handle::of(goal_in(&queue, id)?).place;
        if let Some(command) = terminal.how_to_look(&place) {
            self.log(&format!("INFO {id}: to look at the worker: {command}"));
        }
        Ok((queue, launched.err().map(StartError::why)))
    }

    /// Can the same start work in a moment? `build` is the program of the agent from before.
    fn may_pass(&self, error: &StartError, build: Option<&Build>) -> bool {
        match error {
            StartError::Passing { .. } => true,
            StartError::Ended { .. } => {
                let probe = Probe {
                    scratch: &self.settings.home,
                    limit: Duration::from_secs(10),
                    stop: self.settings.stop,
                };
                self.settings.harness().is_in_flux(build, &probe)
            }
            StartError::Retry(_) | StartError::Final(_) => false,
        }
    }

    /// The round waits too, as it does for a slow start. A person may act on the goal meanwhile, or this process has to
    /// end.
    fn wait_to_start_again(&self, id: &str, seen: &Stamp, why: &str) -> Chain<()> {
        const LOOK: Duration = Duration::from_secs(1);
        let mut left = self.settings.start_retry;
        self.log(&format!(
            "INFO {id}: the agent did not start, but that may pass, so there is another attempt in {}s: {}",
            left.as_secs(),
            one_line(why)
        ));
        while !left.is_zero() && self.is_still(id, seen) && self.pause(left.min(LOOK)) {
            left = left.saturating_sub(LOOK);
        }
        if !self.is_still(id, seen) {
            return Err(overtaken(id));
        }
        self.need_own_home()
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

/// Why the agent of a goal cannot run in its terminal, if that is known before the launch
pub fn refusal(settings: &Settings, goal: &Goal) -> Option<String> {
    let terminal = settings.terminal(facts::backend(settings, goal))?;
    let launch = settings.harness().launch(goal.text("agent_args"));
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

fn branch_of(settings: &Settings, goal: Option<&Goal>, id: &str) -> String {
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
        adopted: !goal.get("adopted").is_null(),
        base: text_of("base"),
        base_known: goal.text("base_commit").is_some(),
        after: after.collect(),
        target: goal.get("target").as_str().map(String::from),
        copy: strings(goal.get("copy")),
    }
}
