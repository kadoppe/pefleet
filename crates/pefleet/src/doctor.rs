//! The command `doctor`: what would stop a goal here, before one starts. It changes nothing.
//!
//! It asks the same questions as a launch, through the same traits. What an answer means for the goals is decided
//! here: whether it stops all of them, only some, or none.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use pefleet_kernel::disk::{Room, enough, in_gb};
use pefleet_kernel::json::items;
use pefleet_kernel::queue::is_of_newer;
use pefleet_kernel::{Goal, Queue, Status};

use crate::drivers::git::Repo;
use crate::drivers::program::Program;
use crate::drivers::{
    Foresight, Harness, Login, Look, Obstacle, Probe, WorkspaceSpec, with_version,
};
use crate::engine::{Engine, Failure, say};
use crate::options::Done;
use crate::place::{self, logical};
use crate::request::Requests;
use crate::scratch::Scratch;
use crate::settings::{ByName, Settings};
use crate::{
    allow, card_check, conf, daemon, facts, files, focus, follow, issue_check, launch, pipelines,
    queue_check, reviews, space, stop, tracker,
};

/// How long a terminal, an agent, git or another program may take to answer. What other commands ask git too, such as
/// whether it ignores the state, has the limit of those.
const LIMIT: Duration = Duration::from_secs(10);

pub fn run(engine: &Engine) -> Done {
    let scratch = Scratch::new("doctor")?;
    let report = examine(
        engine,
        &Probe {
            scratch: scratch.path(),
            limit: LIMIT,
            stop: engine.settings.stop,
        },
    );
    drop(scratch);
    // What was cut off says nothing.
    if engine.settings.stopped() {
        return Err(Failure::Exit(stop::exit_code()));
    }
    say(report.text().trim_end());
    match report.stops() {
        0 => Ok(()),
        _ => Err(Failure::Exit(1)),
    }
}

/// Which goals something concerns
#[derive(Clone, Debug, PartialEq, Eq)]
enum Scope {
    /// Also those that will be added without saying anything else
    Every,
    /// Only these. Empty if the text names them
    Some(BTreeSet<String>),
    /// None of those in the queue
    Later,
}

impl Scope {
    fn goal(goal: &Goal) -> Scope {
        Scope::Some([goal.id().to_string()].into())
    }
}

/// What was found, for a person
#[derive(Debug, Default)]
pub struct Report {
    obstacles: Vec<(Scope, Obstacle)>,
    unclear: Vec<String>,
    fine: Vec<String>,
    /// About the place and the daemon
    about: Vec<String>,
}

impl Report {
    /// The same obstacle for several goals is one.
    fn add(&mut self, scope: Scope, obstacle: Obstacle) {
        let known = self
            .obstacles
            .iter_mut()
            .find(|(_, known)| *known == obstacle);
        let Some((before, _)) = known else {
            self.obstacles.push((scope, obstacle));
            return;
        };
        *before = match (before.clone(), scope) {
            (Scope::Every, _) | (_, Scope::Every) => Scope::Every,
            (Scope::Some(ids), Scope::Some(more)) => {
                Scope::Some(ids.union(&more).cloned().collect())
            }
            (Scope::Some(ids), Scope::Later) | (Scope::Later, Scope::Some(ids)) => Scope::Some(ids),
            (Scope::Later, Scope::Later) => Scope::Later,
        };
    }

    fn look(&mut self, scope: Scope, look: Look) {
        let (list, text) = match look {
            Look::Obstacle(obstacle) => return self.add(scope, obstacle),
            Look::Fine(text) => (&mut self.fine, text),
            Look::Unclear(text) => (&mut self.unclear, text),
        };
        if !list.contains(&text) {
            list.push(text);
        }
    }

    /// How many things would stop a goal that is here, or any goal at all
    pub fn stops(&self) -> usize {
        let stops = |(scope, _): &&(Scope, Obstacle)| *scope != Scope::Later;
        self.obstacles.iter().filter(stops).count()
    }

    /// What stops goals comes first, so that a long list of good news does not hide it.
    pub fn text(&self) -> String {
        let obstacles = |like: fn(&Scope) -> bool| {
            let found = self.obstacles.iter().filter(move |(scope, _)| like(scope));
            let lines = found.map(|(scope, Obstacle { why, repair })| {
                let ids = match scope {
                    Scope::Some(ids) if !ids.is_empty() => {
                        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
                        format!("{}: ", ids.join(", "))
                    }
                    _ => String::new(),
                };
                let why = why.replace('\n', "\n  ");
                format!("- {ids}{why}\n  Repair: {repair}\n")
            });
            lines.collect::<String>()
        };
        let unclear = self.unclear.iter().map(|text| format!("- {text}\n"));
        let mut text = String::new();
        for (title, lines) in [
            (
                "Stops every goal",
                obstacles(|scope| *scope == Scope::Every),
            ),
            (
                "Stops only some goals",
                obstacles(|scope| matches!(scope, Scope::Some(_))),
            ),
            (
                "Stops none of these goals, but worth knowing",
                obstacles(|scope| *scope == Scope::Later),
            ),
            (
                "pefleet cannot tell whether this is fine, so look yourself",
                unclear.collect(),
            ),
        ] {
            if !lines.is_empty() {
                text += &format!("{title}:\n{lines}\n");
            }
        }
        if !self.fine.is_empty() {
            text += &format!("Fine: {}\n", self.fine.join("; "));
        }
        for line in &self.about {
            text += &format!("{line}\n");
        }
        text += &match self.stops() {
            0 => "\nNothing found that would stop a goal.\n".into(),
            1 => "\n1 thing would stop a goal.\n".into(),
            n => format!("\n{n} things would stop a goal.\n"),
        };
        text
    }
}

/// Look at everything. This writes nothing but short-lived files into the directory of the probe.
pub fn examine(engine: &Engine, probe: &Probe) -> Report {
    let settings = &engine.settings;
    let mut report = Report::default();
    let slips = conf::slips(settings);
    let queue = look_at_queue(engine, slips.is_empty(), &mut report);
    let ignored = queue
        .as_ref()
        .map(|queue| queue_check::ignored(engine, queue));
    for files::Flaw { why, repair } in slips.into_iter().chain(ignored.unwrap_or_default()) {
        let repair = repair.unwrap_or_default();
        report.add(Scope::Later, Obstacle { why, repair });
    }
    if let Some(obstacle) = place::not_ignored(settings, &[]) {
        report.add(Scope::Later, obstacle);
    }
    let goals = queue.as_ref().map_or(&[][..], |queue| queue.goals());
    let unfinished = |goal: &&Goal| !matches!(goal.status(), Status::Done { .. });
    let unfinished: Vec<&Goal> = goals.iter().filter(unfinished).collect();

    report
        .about
        .extend(crate::request::overlap::doctor(settings, &unfinished));
    if let Some(obstacle) = allow::stops(settings) {
        report.add(Scope::Every, obstacle);
    }
    if let Some(queue) = &queue {
        look_at_disk(engine, queue, &mut report);
    }
    look_at_terminals(engine, probe, &unfinished, &mut report);
    // The agent of the setting, and every other one that a goal has
    let mut kinds = vec![settings.agent_kind()];
    for goal in &unfinished {
        let kind = settings.agent_kind_of(goal);
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    // The agent of the setting is also that of the goals that will be added.
    let scope_of = |kind: &String| match *kind == settings.agent_kind() {
        true => Scope::Every,
        false => Scope::Some(
            (unfinished.iter())
                .filter(|goal| settings.agent_kind_of(goal) == *kind)
                .map(|goal| goal.id().to_string())
                .collect(),
        ),
    };
    let mut answers = Vec::new();
    for kind in &kinds {
        let agent = settings.harness_of(kind).look(probe);
        answers.push(matches!(agent, Look::Fine(_)));
        report.look(scope_of(kind), agent);
    }
    let dirs = look_at_places(engine, probe, queue.as_ref(), &unfinished, &mut report);
    look_at_tools(engine, probe, goals, &mut report);
    look_at_tracker(engine, probe, &mut report);
    look_at_issue_check(engine, probe, &mut report);
    look_at_follower(engine, probe, queue.as_ref(), &mut report);
    look_at_card_check(engine, probe, &mut report);
    look_at_review_tool(engine, probe, &mut report);

    // If goals use the terminal too, its own trouble has been said.
    let said = |why: &str| report.obstacles.iter().any(|(_, known)| known.why == why);
    if let Some(Obstacle { why, repair }) = cannot_notify(engine).filter(|found| !said(&found.why))
    {
        let why = format!("{why}. Nobody would be told when a goal waits for a person");
        report.add(Scope::Later, Obstacle { why, repair });
    }
    for (kind, answers) in kinds.iter().zip(answers) {
        let of_kind = unfinished
            .iter()
            .filter(|goal| settings.agent_kind_of(goal) == *kind);
        let of_kind: Vec<&Goal> = of_kind.copied().collect();
        let harness = settings.harness_of(kind);
        let mut own_dirs: BTreeSet<PathBuf> = (dirs.iter())
            .filter(|(_, kinds)| kinds.contains(kind))
            .map(|(dir, _)| dir.clone())
            .collect();
        if own_dirs.is_empty() && *kind == settings.agent_kind() {
            own_dirs.insert(settings.cwd.clone());
        }
        let about = Agent {
            harness: &*harness,
            goals: &of_kind,
            scope: scope_of(kind),
        };
        look_at_logins(engine, about, probe, own_dirs, answers, &mut report);
    }
    report
        .about
        .push(format!("State: {}", settings.home.display()));
    report.about.extend(other_by_name(settings, probe));
    if let Some(sandbox) = settings.sandbox() {
        report.about.push(format!(
            "This is the sandbox {}. Notifications go into {}",
            sandbox.dir().display(),
            sandbox.notifications().display()
        ));
    }
    report.about.push(match daemon::running(&settings.home) {
        Some(pid) => format!("The daemon is running (PID {pid})"),
        None => format!(
            "No daemon is running. To start it: {}",
            settings.command("start")
        ),
    });
    report
}

/// What workers would reach if a request called `pefleet` by its name, unless that is this one. Nothing has to be
/// repaired, because requests name the path then.
fn other_by_name(settings: &Settings, probe: &Probe) -> Option<String> {
    let found = match settings.by_name() {
        ByName::This => return None,
        ByName::Nothing => "no pefleet is in the PATH".into(),
        ByName::Another(path) => {
            let program = Program::new(&path);
            let version = with_version("pefleet", &program, &["--version"], probe);
            format!("another {version} is in the PATH, {}", path.display())
        }
    };
    let (own, path) = (env!("CARGO_PKG_VERSION"), settings.executable.display());
    Some(format!(
        "As far as doctor can see, {found}. So requests tell workers to call this one, {own}, by its path: {path}"
    ))
}

/// What keeps notifications from a person, as far as that is known without showing one
fn cannot_notify(engine: &Engine) -> Option<Obstacle> {
    let settings = &engine.settings;
    // They go into a file then.
    if settings.sandbox().is_some() {
        return None;
    }
    let Some(program) = settings.notifier() else {
        let Obstacle { why, repair } = settings.terminal(&settings.backend)?.cannot_notify()?;
        let repair = format!("{repair}, or set PEFLEET_NOTIFY to a program that reaches you");
        return Some(Obstacle { why, repair });
    };
    let name = program.path.to_string_lossy();
    program.find().is_none().then(|| Obstacle {
        why: format!("PEFLEET_NOTIFY is {name}, but there is no such program"),
        repair: "set it to a program that exists, or leave it empty".into(),
    })
}

fn look_at_queue(engine: &Engine, conf_is_fine: bool, report: &mut Report) -> Option<Queue> {
    let settings = &engine.settings;
    let path = engine.store.path.display();
    if !engine.store.path.is_file() {
        let why = format!("there is no queue at {path}");
        let repair = settings.command("init");
        report.add(Scope::Every, Obstacle { why, repair });
        return None;
    }
    let repair = format!("edit {path}, then: {}", settings.command("check"));
    match queue_check::inspect(engine) {
        Ok((queue, lines)) => {
            let count = queue.goals().len();
            let goals = if count == 1 { "goal" } else { "goals" };
            let fine = lines.is_empty();
            for files::Flaw { why, repair: own } in lines {
                let repair = own.unwrap_or_else(|| repair.clone());
                report.add(Scope::Some(BTreeSet::new()), Obstacle { why, repair });
            }
            if fine {
                let settings = if conf_is_fine { "settings and " } else { "" };
                let text = format!("{settings}queue ({count} {goals})");
                report.look(Scope::Every, Look::Fine(text));
            }
            // Only new goals from issues need this record.
            if let Err(why) = queue.check_taken() {
                report.add(Scope::Later, Obstacle { why, repair });
            }
            // Only the order of goals depends on this one.
            if let Err(why) = queue.check_focus() {
                let repair = focus::repair(engine);
                report.add(Scope::Later, Obstacle { why, repair });
            }
            Some(queue)
        }
        Err(Failure::Told(why) | Failure::Lines(why)) => {
            let newer = engine.store.json().is_ok_and(|json| is_of_newer(&json));
            let repair = match newer {
                true => "update pefleet, and leave the queue as it is".into(),
                false => repair,
            };
            report.add(Scope::Every, Obstacle { why, repair });
            None
        }
        // It ends with one of those two.
        Err(Failure::Usage | Failure::Exit(_)) => None,
    }
}

/// Asked anew, because no round may have looked since somebody has made room.
fn look_at_disk(engine: &Engine, queue: &Queue, report: &mut Report) {
    let config = &engine.settings.kernel;
    let rooms = space::rooms(&engine.settings, queue);
    if let Some(Room { path, free }) = queue.short_of(&rooms, config) {
        let free = in_gb(*free);
        let needed = in_gb(enough(config.min_free));
        let why = format!(
            "only {free} are free on the disk of {path}. No new goal starts until {needed} are, and those under way go on"
        );
        let mut repair = format!("make room there. {}", Queue::DISK_LIMIT_HINT);
        for (id, note) in crate::tidy::disk_notes(&engine.settings, queue) {
            repair += &format!("\n    {id}  {note}");
        }
        report.add(Scope::Every, Obstacle { why, repair });
    }
}

/// The terminals of the goals, or the one of the setting if there are no goals
fn look_at_terminals(engine: &Engine, probe: &Probe, goals: &[&Goal], report: &mut Report) {
    let settings = &engine.settings;
    let mut users: BTreeMap<&str, Vec<&Goal>> = BTreeMap::new();
    for goal in goals {
        users
            .entry(facts::backend(settings, goal))
            .or_default()
            .push(goal);
    }
    if goals.is_empty() {
        users.insert(&settings.backend, Vec::new());
    }
    for (backend, goals) in users {
        // If there is no such terminal, that is a problem of the queue, and has been said with the others.
        let Some(terminal) = settings.terminal(backend) else {
            continue;
        };
        let look = match terminal.look(probe) {
            Look::Obstacle(Obstacle { why, repair }) => {
                let other = match backend == settings.backend {
                    true => "Or choose another terminal with PEFLEET_BACKEND",
                    false => "Or give the goal another backend",
                };
                let repair = format!("{repair}. {other}");
                Look::Obstacle(Obstacle { why, repair })
            }
            look => look,
        };
        let scope = if backend == settings.backend {
            Scope::Every
        } else {
            Scope::Some(goals.iter().map(|goal| goal.id().into()).collect())
        };
        report.look(scope, look);
    }
}

/// The places that goals would be given, or the one that the first goal would get if there are none. Returns the
/// directories, in which the agent can ask for things too.
fn look_at_places(
    engine: &Engine,
    probe: &Probe,
    queue: Option<&Queue>,
    goals: &[&Goal],
    report: &mut Report,
) -> BTreeMap<PathBuf, BTreeSet<String>> {
    let settings = &engine.settings;
    let workspace = settings.workspace();
    // The directories in which workers will start, with their agents
    let mut dirs: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    let tool = workspace.look(probe);
    let works = !matches!(tool, Some(Look::Obstacle(_)));
    if let Some(look) = tool {
        report.look(Scope::Every, look);
    }
    // Others are there already. A pending goal can have a worktree from an earlier attempt, and is launched again.
    let new = |goal: &&&Goal| goal.status() == Status::Pending || goal.text("worktree").is_none();
    let mut specs: Vec<(Option<&Goal>, WorkspaceSpec)> = Vec::new();
    for goal in goals.iter().filter(new) {
        // Like a launch, but absolute, because it is shown to a person in some directory.
        let cwd = logical(&settings.cwd.join(goal.text("cwd").unwrap_or(".")));
        if let Some(queue) = queue {
            specs.push((Some(goal), launch::spec(settings, queue, goal, cwd)));
        }
    }
    if goals.is_empty() {
        let cwd = settings.cwd.clone();
        specs.push((
            None,
            WorkspaceSpec {
                cwd,
                ..WorkspaceSpec::default()
            },
        ));
    }
    let (mut found, mut all_found) = (None, true);
    let mut branches = BTreeSet::new();
    for (goal, spec) in specs {
        let kind = goal.map_or_else(
            || settings.agent_kind(),
            |goal| settings.agent_kind_of(goal),
        );
        dirs.entry(spec.cwd.clone()).or_default().insert(kind);
        // Each goal can take a while if its repository does not answer, and nobody reads the rest then.
        if !works || settings.stopped() {
            continue;
        }
        let git = settings.git().within(probe.limit, probe.scratch);
        let requests = Requests {
            settings,
            git: &git,
        };
        let only = |own: bool| match goal {
            Some(goal) if own => Scope::goal(goal),
            _ => Scope::Every,
        };
        let elsewhere = spec.cwd != settings.cwd;
        let Foresight {
            start,
            own,
            target,
            cannot_commit,
            merges,
            from: _,
        } = workspace.foresee(&spec, probe);
        match start {
            Look::Fine(text) => found = Some(text),
            trouble => {
                all_found = false;
                let scope = only(own || elsewhere || spec.base.is_some());
                report.look(scope, trouble);
            }
        }
        if let Some(obstacle) = cannot_commit {
            let scope = match settings.require_commit {
                true => only(elsewhere),
                false if merges => only(true),
                false => Scope::Later,
            };
            report.add(scope, obstacle);
        }
        match target {
            Some(Ok(branch)) => {
                branches.insert(branch);
            }
            Some(Err(why)) => {
                let scope = match requests.wants(goal, "target") {
                    true => only(true),
                    false => Scope::Later,
                };
                let why = format!(
                    "{why}, so the work has no branch that it is meant for. Requests with {{{{target}}}} need one, such as those of the pipelines that open pull requests"
                );
                let repair =
                    "check out a branch, or set PEFLEET_BASE or the base of the goal to one. If the goal has been launched before, set its target in queue.json".into();
                report.add(scope, Obstacle { why, repair });
            }
            None => {}
        }
        // A goal gets its branch and its starting commit with its worktree.
        let gaps = goal.filter(|_| !settings.kernel.worktree);
        let gaps = gaps.map_or(Vec::new(), |goal| requests.gaps(goal));
        if git.was_silent() {
            // Then a target can be missing only because of that.
            all_found = false;
            let (secs, dir) = (probe.limit.as_secs(), spec.cwd.display());
            let why = format!("git did not answer within {secs}s in {dir}");
            report.look(Scope::Every, Look::Unclear(why));
            continue;
        }
        if !gaps.is_empty() {
            let gaps: Vec<String> = gaps.iter().map(|name| format!("{{{{{name}}}}}")).collect();
            let gaps = gaps.join(" and ");
            let why =
                format!("the requests use {gaps}, which the goal does not have without a worktree");
            let repair = "set PEFLEET_WORKTREE=1, or use steps that do not need this".into();
            report.add(only(true), Obstacle { why, repair });
        }
    }
    report.fine.extend(found.filter(|_| all_found));
    if !branches.is_empty() {
        let target = format!("target branch ({})", joined(&branches));
        report.fine.push(target);
    }
    dirs
}

/// An agent and the goals that it works for
struct Agent<'a> {
    harness: &'a dyn Harness,
    goals: &'a [&'a Goal],
    scope: Scope,
}

/// Whether the agent finds a login in these directories, and what else a person has to look at there. A directory can
/// bring a login of its own. An agent that does not answer is not asked again.
fn look_at_logins(
    engine: &Engine,
    agent: Agent,
    probe: &Probe,
    dirs: BTreeSet<PathBuf>,
    mut answers: bool,
    report: &mut Report,
) {
    let Agent {
        harness,
        goals,
        scope,
    } = agent;
    let own: Vec<&str> = goals.iter().filter_map(|g| g.text("agent_args")).collect();
    let own = own.join(" ");
    let mut found = Vec::new();
    for dir in dirs {
        let login = match answers {
            true => {
                let git = engine.settings.git().within(probe.limit, probe.scratch);
                let repo = Repo {
                    git: &git,
                    dir: &dir,
                };
                let main = repo.main_checkout();
                match git.was_silent() {
                    // A key for the whole repository could be in the main checkout.
                    true => Login::Unknown,
                    false => harness.login(&dir, main.as_deref(), &own, probe),
                }
            }
            false => Login::Unknown,
        };
        answers &= login != Login::NoAnswer;
        let text = harness.to_look_at(&dir, &login);
        report.look(scope.clone(), Look::Unclear(text));
        found.push((dir, login));
    }
    if found.iter().all(|(_, login)| *login == Login::Done) {
        report.fine.push("login".into());
    }
    let mut missing = found.iter().filter_map(|(dir, login)| match login {
        Login::Missing(obstacle) => Some((dir, obstacle)),
        _ => None,
    });
    // One login is enough for all of them.
    if found.iter().all(|(_, l)| matches!(l, Login::Missing(_))) {
        if let Some((_, obstacle)) = missing.next() {
            report.add(scope, obstacle.clone());
        }
        return;
    }
    for (dir, Obstacle { why, repair }) in missing {
        let why = format!("{why}, for goals in {}", dir.display());
        let repair = repair.clone();
        report.add(Scope::Some(BTreeSet::new()), Obstacle { why, repair });
    }
}

/// What is known about the use of a program
#[derive(Default)]
struct Use {
    extensions: BTreeSet<String>,
    goals: BTreeSet<String>,
    /// Pipelines of the user, with which a goal may be added
    pipelines: BTreeSet<String>,
}

/// The programs that the checks and watchers of the goals need. Nobody reads about one that nothing here uses.
fn look_at_tools(engine: &Engine, probe: &Probe, goals: &[Goal], report: &mut Report) {
    let settings = &engine.settings;
    let mut uses: BTreeMap<String, Use> = BTreeMap::new();
    let mut note = |step: &serde_json::Value, who: &dyn Fn(&mut Use)| {
        for (kind, name) in files::references(step) {
            let file = files::find(settings, kind, &name).filter(|_| kind == "extensions");
            for tool in file.map_or(Vec::new(), |file| files::needs(&file)) {
                let found = uses.entry(tool).or_default();
                found.extensions.insert(name.clone());
                who(found);
            }
        }
    };
    for goal in goals {
        let who = |found: &mut Use| found.goals.extend([goal.id().into()]);
        if matches!(goal.status(), Status::Done { .. }) {
            // It may still be watched.
            if let Some(gate) = goal.watch_gate().filter(|_| !goal.watchers().is_empty()) {
                let step = serde_json::json!({"watch": gate.get("watch"), "watch_checks": gate.get("watch_checks")});
                note(&step, &who);
            }
            continue;
        }
        for step in items(goal.get("steps")) {
            note(step, &who);
        }
    }
    let installed = pipelines::installed(settings);
    for (name, file, pipeline) in pipelines::own(settings) {
        let pipeline = match pipeline {
            Ok(pipeline) => pipeline,
            Err(lines) => {
                let (why, repair) = (lines.join("\n"), pipelines::repair(&file));
                report.add(Scope::Later, Obstacle { why, repair });
                continue;
            }
        };
        report
            .about
            .extend(pipelines::told(settings, &name, &file, &pipeline));
        report
            .about
            .extend(pipelines::possible_copy(&name, &pipeline, &installed));
        for step in items(&pipeline.steps) {
            note(step, &|found| found.pipelines.extend([name.clone()]));
        }
    }
    for (name, found) in uses {
        let look = match settings.tool(&name).look(probe) {
            Look::Obstacle(Obstacle { why, repair }) => {
                let mut users = joined(&found.extensions);
                if found.goals.is_empty() {
                    users += &format!(" in your pipelines: {}", joined(&found.pipelines));
                }
                let why = format!("{why} (needed by {users})");
                Look::Obstacle(Obstacle { why, repair })
            }
            // Nothing here needs it yet.
            Look::Fine(_) if found.goals.is_empty() => continue,
            look => look,
        };
        let scope = if found.goals.is_empty() {
            Scope::Later
        } else {
            Scope::Some(found.goals)
        };
        report.look(scope, look);
    }
}

/// The programs that an extension for the whole queue needs. No goal needs it, so this stops none.
fn look_at_needs(settings: &Settings, probe: &Probe, file: &Path, name: &str, report: &mut Report) {
    for tool in files::needs(file) {
        let look = match settings.tool(&tool).look(probe) {
            Look::Obstacle(Obstacle { why, repair }) => {
                let why = format!("{why} (needed by {name})");
                Look::Obstacle(Obstacle { why, repair })
            }
            look => look,
        };
        report.look(Scope::Later, look);
    }
}

/// The program that looks at the text of cards, if there is one. Without it, cards are stored all the same.
fn look_at_card_check(engine: &Engine, probe: &Probe, report: &mut Report) {
    let settings = &engine.settings;
    let name = settings.card_check();
    if name.is_empty() {
        return;
    }
    match card_check::program(settings) {
        Ok(file) => look_at_needs(settings, probe, &file, &name, report),
        Err(why) => {
            let repair =
                "set PEFLEET_CARD_CHECK to an extension that can run, or leave it empty".into();
            report.add(Scope::Later, Obstacle { why, repair });
        }
    }
}

/// The tool in which the person reviews goals, if there is one. No goal stops without it.
fn look_at_review_tool(engine: &Engine, probe: &Probe, report: &mut Report) {
    let settings = &engine.settings;
    if settings.review_tool().is_empty() {
        if settings.kernel.needs_review {
            let why = "PEFLEET_NEEDS_REVIEW is on, but PEFLEET_REVIEW_TOOL is empty, so you can open a gate that needs a review only with approve --without-review".into();
            let repair = "set PEFLEET_REVIEW_TOOL to an extension for reviews, such as review/crit, unless another program of yours writes verdicts".into();
            report.add(Scope::Later, Obstacle { why, repair });
        }
        return;
    }
    match reviews::tool(settings) {
        Ok(tool) => look_at_needs(settings, probe, &tool.path, &settings.review_tool(), report),
        Err(why) => {
            let repair =
                "set PEFLEET_REVIEW_TOOL to an extension that can run, or leave it empty".into();
            report.add(Scope::Later, Obstacle { why, repair });
        }
    }
}

/// The program that asks about issues, if there is one. Goals that are here do not need it, so this stops none.
fn look_at_tracker(engine: &Engine, probe: &Probe, report: &mut Report) {
    let settings = &engine.settings;
    if settings.tracker.is_empty() {
        return;
    }
    let file = match tracker::program(settings) {
        Ok(file) => file,
        Err(why) => {
            let repair =
                "set PEFLEET_TRACKER to an extension that can run, or leave it empty".into();
            return report.add(Scope::Later, Obstacle { why, repair });
        }
    };
    look_at_needs(settings, probe, &file, &settings.tracker, report);
    if settings.tracker_people.is_empty() {
        let why = "PEFLEET_TRACKER_PEOPLE is empty, so no goal can be made from an issue".into();
        let repair = "set it to the IDs of the people whose issues count, separated by blanks. As long as it is empty, `add` with `--from` and an issue of yours says what your ID is".into();
        report.add(Scope::Later, Obstacle { why, repair });
    }
}

/// The program that says what an issue lacks. Without a tracker, nobody asks it.
fn look_at_issue_check(engine: &Engine, probe: &Probe, report: &mut Report) {
    let settings = &engine.settings;
    let Some(name) = settings
        .issue_check
        .as_ref()
        .filter(|_| !settings.tracker.is_empty())
    else {
        return;
    };
    let repair = "set PEFLEET_ISSUE_CHECK to an extension that can run, or to 0 to switch it off. If it is issue/form and a daemon from before an update is running, restart that one";
    match issue_check::program(settings, name) {
        Ok(file) => look_at_needs(settings, probe, &file, name, report),
        Err(why) => {
            let repair = repair.into();
            report.add(Scope::Later, Obstacle { why, repair });
        }
    }
}

/// The program that says who has the next move at the gates, if there is one. Without it, the gates are as they were.
fn look_at_follower(engine: &Engine, probe: &Probe, queue: Option<&Queue>, report: &mut Report) {
    let settings = &engine.settings;
    if settings.follow.is_empty() {
        if settings.kernel.follow_approves {
            let why =
                "PEFLEET_FOLLOW_APPROVES is on, but PEFLEET_FOLLOW is empty, so it opens no gate"
                    .into();
            let repair = "set PEFLEET_FOLLOW to the program that says what is merged, such as follow/github, or leave both out".into();
            report.add(Scope::Later, Obstacle { why, repair });
        }
        return;
    }
    let repair =
        || "set PEFLEET_FOLLOW to an extension that can run, or leave it empty".to_string();
    let file = match follow::program(settings) {
        Ok(file) => file,
        Err(why) => {
            let repair = repair();
            return report.add(Scope::Later, Obstacle { why, repair });
        }
    };
    look_at_needs(settings, probe, &file, &settings.follow, report);
    let asked = queue.filter(|queue| queue.followed().next().is_some());
    if let Some((_, Some(why))) = asked.map(Queue::follow_record) {
        let why = format!("the follower was broken the last time it was asked: {why}");
        let repair = format!("{}. The next round asks it again", repair());
        report.add(Scope::Later, Obstacle { why, repair });
    }
}

fn joined(names: &BTreeSet<String>) -> String {
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    names.join(", ")
}
