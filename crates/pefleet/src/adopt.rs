//! `adopt`: put work into the queue that was started without pefleet, at a later step, as if pefleet had brought
//! it there. The branch exists, and so may the worktree and even the agent.

use std::path::{Path, PathBuf};

use pefleet_kernel::event::{AdoptedAgent, Asked};
use pefleet_kernel::json::{Map, alt, get, items, text, truthy};
use pefleet_kernel::text::agent_name;
use pefleet_kernel::{Event, Kind, Queue, Status, decide};
use serde_json::{Value, json};

use crate::drivers::git::Repo;
use crate::drivers::program::Program;
use crate::drivers::{FoundAgent, Handover, Status as AgentStatus};
use crate::engine::{Engine, Failure, now, say};
use crate::files;
use crate::launch;
use crate::options::{
    CANNOT_PARSE, Done, Options, PROMPT_FILE, failure, keep_fit, need_fit, need_one_text,
    need_queue, read_pipeline, read_steps, separated, text_and_options, text_from, told,
    until_option, unused, with_terminals,
};
use crate::place::{is_same, logical};
use crate::scratch;
use crate::settings::Settings;
use crate::stop::Deaf;

const USAGE: &str = "usage: adopt <id> <prompt>|--prompt-file FILE --pipeline NAME|--steps-file JSON --branch NAME --at STEP [--worktree PATH] [--agent NAME|PANE] [--park REASON] [--note TEXT] [--base REF] [--base-commit SHA] [--asked WATCHER=KEY]... [--resources r,s]... [--timeout-min N] [--cwd DIR] [--agent-kind KIND] [--agent-args ARGS] [--copy PATH]... [--setup CMD] [--backend {{terminals}}] [--ask-person] [--fits REASON]";

/// What the person has said
#[derive(Default)]
struct Wish<'a> {
    id: &'a str,
    prompt: String,
    steps: Value,
    branch: &'a str,
    at: &'a str,
    worktree: Option<&'a str>,
    agent: Option<&'a str>,
    park: Option<&'a str>,
    note: Option<&'a str>,
    base: &'a str,
    base_commit: &'a str,
    asked: Vec<&'a str>,
    resources: Vec<&'a str>,
    timeout: Option<&'a str>,
    cwd: &'a str,
    agent_kind: &'a str,
    agent_args: &'a str,
    copy: Vec<&'a str>,
    setup: Option<&'a str>,
    backend: &'a str,
    ask_person: bool,
    fits: Option<&'a str>,
}

fn wish<'a>(settings: &'a Settings, words: &[&'a str]) -> Result<Wish<'a>, Failure> {
    let (id, (written, options)) = match words {
        [id, rest @ ..] if !id.is_empty() && !id.starts_with('-') => (id, text_and_options(rest)),
        _ => return told(with_terminals(USAGE)),
    };
    if written == Some("") {
        return told(with_terminals(USAGE));
    }
    let (text, rest) = until_option(&words[1..]);
    need_one_text(settings, &["adopt", id], text, rest, "prompt")?;
    let mut from_file = None;
    let mut wish = Wish {
        id,
        ..Wish::default()
    };
    let mut options = Options::of(options, USAGE);
    while let Some(option) = options.pop() {
        if option == "--ask-person" {
            wish.ask_person = options.flag(option)?;
            continue;
        }
        let value = options.value_of(option)?;
        let given = || match value {
            "" => told(format!("{option} is empty")),
            value => Ok(Some(value)),
        };
        match option {
            PROMPT_FILE => from_file = Some(value),
            "--pipeline" | "--steps-file" if !wish.steps.is_null() => {
                return told("use either --pipeline or --steps-file");
            }
            "--pipeline" => wish.steps = read_pipeline(settings, value)?,
            "--steps-file" => {
                wish.steps = read_steps(
                    settings,
                    &settings.here.join(value),
                    "step definitions",
                    value,
                )?;
            }
            "--branch" => wish.branch = value,
            "--at" => wish.at = value,
            "--worktree" => wish.worktree = given()?,
            "--agent" => wish.agent = given()?,
            "--park" => wish.park = Some(value),
            "--note" => wish.note = given()?,
            "--base" => wish.base = value,
            "--base-commit" => wish.base_commit = value,
            "--asked" => wish.asked.push(value),
            "--resources" => wish.resources.extend(separated(value)),
            "--timeout-min" => wish.timeout = Some(value),
            "--cwd" => wish.cwd = value,
            "--agent-kind" if value.trim().is_empty() => {
                return told("--agent-kind needs the name of an agent");
            }
            "--agent-kind" => wish.agent_kind = value,
            "--agent-args" => wish.agent_args = value,
            "--copy" => wish.copy.push(value),
            "--setup" => wish.setup = Some(value),
            "--backend" => wish.backend = value,
            "--fits" => wish.fits = Some(value),
            _ => return options.unknown(option),
        }
    }
    let Some(prompt) = text_from(settings, written, from_file, "prompt")? else {
        return told(with_terminals(USAGE));
    };
    wish.prompt = prompt;
    if wish.steps.is_null() || wish.branch.is_empty() || wish.at.is_empty() {
        return told(with_terminals(USAGE));
    }
    if !settings.kernel.worktree {
        return told("adopt needs worktrees, but PEFLEET_WORKTREE turns them off");
    }
    if wish.agent.is_some() {
        if wish.worktree.is_none() {
            return told("--agent needs --worktree, the worktree the agent works in");
        }
        let backend = backend(settings, &wish);
        let terminal = settings.terminal(backend);
        if !terminal.is_some_and(|terminal| terminal.handover().is_some()) {
            let all = settings.all_terminals();
            let others = all.iter().filter_map(|terminal| terminal.handover());
            let others: Vec<&str> = others.map(Handover::title).collect();
            return told(format!(
                "only {} can hand over an agent. Leave out --agent to start a new worker",
                others.join(" and ")
            ));
        }
        // The agent stays where it is, whatever the setting says later.
        wish.backend = backend;
    }
    Ok(wish)
}

fn backend<'a>(settings: &'a Settings, wish: &Wish<'a>) -> &'a str {
    match wish.backend {
        "" => &settings.backend,
        own => own,
    }
}

/// The position of the step
fn position(wish: &Wish) -> Result<usize, Failure> {
    let at = wish.at;
    let found = items(&wish.steps)
        .iter()
        .position(|step| get(step, "name") == at);
    let Some(found) = found else {
        return told(format!("there is no step {at}"));
    };
    if wish.park == Some("") {
        return told("--park needs a reason");
    }
    Ok(found)
}

/// The errands that were tried before. A key can contain "=". Blanks around it do not count, as in the output of
/// a watcher.
fn asked(wish: &Wish) -> Result<Vec<Asked>, Failure> {
    let steps = items(&wish.steps).iter();
    let watchers: Vec<&Value> = steps.flat_map(|step| items(get(step, "watch"))).collect();
    let understand = |asked: &&str| {
        let (watcher, key) = asked.split_once('=').unwrap_or((asked, ""));
        let key = key.trim();
        if key.is_empty() || key.contains('\n') {
            return told(format!(
                "--asked needs WATCHER=KEY with a key on one line: {watcher}"
            ));
        }
        if !watchers.iter().any(|known| *known == watcher) {
            return told(format!("--asked: no gate has the watcher {watcher}"));
        }
        Ok(Asked {
            watcher: watcher.into(),
            key: key.into(),
        })
    };
    wish.asked.iter().map(understand).collect()
}

/// Where the work is, according to git
struct Found {
    main: PathBuf,
    worktree: Option<PathBuf>,
    /// The path from the top of the repository to where the worker works
    prefix: String,
    /// The directory that outlives the worktree
    cwd: PathBuf,
    tip: String,
    /// The commit where the branch started, and the ref it started from
    start: String,
    from: String,
    /// The branch that the work is meant for
    meant: String,
}

/// Look at the repository. None of this depends on the queue, and it can take a while.
fn find(settings: &Settings, git: &Program, wish: &Wish, at: usize) -> Result<Found, Failure> {
    let repo = |dir: &'_ Path| -> RepoAt { RepoAt(git.clone(), dir.into()) };
    let cwd = logical(&settings.goal_dir(wish.cwd)?);
    if !cwd.is_dir() {
        return told("the working directory does not exist");
    }
    let here = repo(&cwd);
    let not_git = || Failure::Told(format!("not a git repository: {}", cwd.display()));
    let (top, prefix) = here.at().toplevel_and_prefix().ok_or_else(not_git)?;
    let listed = here.at().worktrees();
    let main = listed.first().ok_or_else(not_git)?.path.clone();
    settings.need_repository_inside(git, &cwd)?;
    let in_main = repo(&main);
    let in_main = in_main.at();
    let branch = wish.branch;
    if !in_main.has_branch(branch) {
        return told(format!(
            "there is no local branch {branch} (adopt never creates one)"
        ));
    }
    let place = listed.iter().find(|w| w.branch.as_deref() == Some(branch));
    let place = place.map(|listed| listed.path.clone());
    let is_listed = |path: &Path| listed.iter().any(|listed| listed.path == path);

    let mut outlives = cwd.clone();
    let mut worktree = None;
    if let Some(given) = wish.worktree {
        let top_of_it = repo(&settings.here.join(given)).at().toplevel();
        let Some(wt) = top_of_it.filter(|wt| is_listed(wt)) else {
            return told(format!("not a worktree of {}: {given}", main.display()));
        };
        if let Some(sandbox) = settings.sandbox() {
            sandbox.need("the worktree", &wt)?;
        }
        let shown = wt.display();
        if wt == main {
            return told(format!(
                "the main checkout cannot be the worktree of a goal: {shown}"
            ));
        }
        let mut worktrees = settings.worktrees();
        worktrees.git = git.clone();
        if let Some(why) = worktrees.unfinished(&main, &wt)? {
            return told(format!("{shown} is no whole worktree: {why}"));
        }
        let Some(current) = repo(&wt).at().current_branch() else {
            return told(format!(
                "the worktree is not on any branch (detached HEAD): {shown}"
            ));
        };
        let mut so_far = items(&wish.steps)[..=at].iter();
        let may_stray = so_far.any(|step| *get(step, "any_branch") == true);
        if current != branch && !may_stray {
            return told(format!(
                "the worktree is on another branch: {shown} ({current})"
            ));
        }
        if !wt.join(&prefix).is_dir() {
            return told(format!(
                "the working directory does not exist in the worktree: {prefix}"
            ));
        }
        // The directory has to outlive the worktree.
        if top == wt {
            outlives = below(&main, &prefix);
            if !repo(&outlives).at().is_inside_work_tree() {
                let what = if prefix.is_empty() {
                    "working tree"
                } else {
                    &prefix
                };
                return told(format!(
                    "there is no {what} in the main checkout. Say with --cwd where a new worker would start"
                ));
            }
        }
        worktree = Some(wt);
    } else {
        let future = future_place(settings, &main, wish.id);
        let shown = future.display();
        if !future.exists() && is_listed(&future) {
            return told(format!(
                "the worktree {shown} is gone, but git still lists it. Run git worktree prune first"
            ));
        }
        let ours = place.as_ref().is_some_and(|place| is_same(&future, place));
        if future.symlink_metadata().is_ok() && !ours {
            return told(format!(
                "something is in the place of the worktree: {shown}"
            ));
        }
    }
    if let Some(place) = place.filter(|place| Some(place) != worktree.as_ref()) {
        let shown = place.display();
        return told(if place == main {
            format!(
                "the main checkout is on the branch {branch}. Switch it to another one first: {shown}"
            )
        } else if !place.is_dir() {
            format!(
                "the worktree of the branch {branch} is gone: {shown}. Run git worktree prune first"
            )
        } else {
            format!(
                "the branch {branch} is checked out in {shown}. Use --worktree to take that over too"
            )
        });
    }
    // During a rebase, git does not list the branch, but does not let anybody else check it out either.
    if in_main
        .rebasing()
        .iter()
        .flatten()
        .any(|busy| busy == branch)
    {
        return told(format!(
            "the branch {branch} is in the middle of a rebase. Finish that first"
        ));
    }

    // Look at the base from the main checkout. In the worktree of the goal, HEAD would be the goal itself.
    let from = if wish.base.is_empty() {
        &settings.base
    } else {
        wish.base
    };
    let meant = in_main.target_from(from).filter(|meant| meant != branch);
    let Some(meant) = meant.filter(|meant| !meant.is_empty()) else {
        return told(format!(
            "cannot tell which branch the work is meant for (from {from}). Name one with --base"
        ));
    };
    let Some(tip) = in_main.branch_tip(branch) else {
        return told(format!("cannot read the branch {branch}"));
    };
    let start = if wish.base_commit.is_empty() {
        in_main.merge_base(&tip, from).ok_or_else(|| {
            format!(
                "{branch} and {from} have no commit in common. Name the start with --base-commit"
            )
        })?
    } else {
        let given = wish.base_commit;
        let start = in_main.commit(given);
        let start = start.ok_or_else(|| format!("no such commit: {given}"))?;
        if !in_main.is_ancestor(&start, &tip) {
            return told(format!(
                "the base commit is not an ancestor of {branch}: {given}"
            ));
        }
        start
    };
    Ok(Found {
        worktree,
        prefix,
        cwd: outlives,
        tip,
        start,
        from: from.into(),
        meant,
        main,
    })
}

/// A directory and the git to ask about it
struct RepoAt(Program, PathBuf);

impl RepoAt {
    fn at(&self) -> Repo<'_> {
        Repo {
            git: &self.0,
            dir: &self.1,
        }
    }
}

fn below(dir: &Path, prefix: &str) -> PathBuf {
    // Joining nothing would add a slash.
    if prefix.is_empty() {
        dir.into()
    } else {
        dir.join(prefix)
    }
}

/// Where a goal without a worktree will get one
fn future_place(settings: &Settings, main: &Path, id: &str) -> PathBuf {
    let root = settings.worktrees().root_of(main);
    root.canonicalize().unwrap_or(root).join(id)
}

fn new_goal(wish: &Wish, found: &Found) -> Result<Map, Failure> {
    let timeout = match wish.timeout.map(serde_json::from_str::<Value>) {
        None => Value::Null,
        Some(Ok(timeout)) => timeout,
        Some(Err(_)) => return told(CANNOT_PARSE),
    };
    let mut goal = Map::new();
    let mut set = |key: &str, value: Value| {
        goal.insert(key.into(), value);
    };
    set("id", json!(wish.id));
    set("prompt", json!(wish.prompt));
    set("cwd", json!(found.cwd.to_string_lossy()));
    set("after", json!([]));
    set("resources", json!(wish.resources));
    set("steps", wish.steps.clone());
    set("branch", json!(wish.branch));
    set("repo", json!(found.main.to_string_lossy()));
    set("base_commit", json!(found.start));
    set("base_ref", json!(found.from));
    set("target", json!(found.meant));
    set("adopted", json!({"at": now()}));
    if !timeout.is_null() {
        set("timeout_min", timeout);
    }
    for (key, value) in [
        ("base", wish.base),
        ("backend", wish.backend),
        ("agent_kind", wish.agent_kind),
        ("agent_args", wish.agent_args),
    ] {
        if !value.is_empty() {
            set(key, json!(value));
        }
    }
    if !wish.copy.is_empty() {
        set("copy", json!(wish.copy));
    }
    if let Some(setup) = wish.setup {
        set("setup", json!(setup));
    }
    if wish.ask_person {
        set("ask_person", json!(true));
    }
    if let Some(worktree) = &found.worktree {
        let workdir = below(worktree, &found.prefix);
        set("worktree", json!(worktree.to_string_lossy()));
        set("workdir", json!(workdir.to_string_lossy()));
    }
    Ok(goal)
}

/// Fails if git has left a question without an answer. That looks like a no, for example like a branch that nobody uses.
fn need_answers(git: &Program, dir: &Path) -> Result<(), String> {
    match git.was_silent() {
        true => Err(format!(
            "git does not answer in {}, so nothing was done. Find out what holds it up, then try again",
            dir.display()
        )),
        false => Ok(()),
    }
}

fn main_of(git: &Program, dir: &str) -> Result<Option<PathBuf>, String> {
    let dir = Path::new(dir);
    let main = Repo { git, dir }.main_checkout();
    need_answers(git, dir).map(|()| main)
}

/// Another goal that has not started, but would find the worktree at its own place, and use it
fn uses_place(
    settings: &Settings,
    git: &Program,
    queue: &Queue,
    worktree: &Path,
) -> Result<Option<String>, String> {
    let name = worktree.file_name().and_then(|name| name.to_str());
    let Some((name, other)) = name.and_then(|name| Some((name, queue.goal(name)?))) else {
        return Ok(None);
    };
    if matches!(other.status(), Status::Done { .. }) || !other.get("worktree").is_null() {
        return Ok(None);
    }
    let main = main_of(git, other.text("cwd").unwrap_or("."))?;
    let place = main.map(|main| future_place(settings, &main, name));
    let is_its = place.is_some_and(|place| is_same(&place, worktree));
    Ok(is_its.then(|| name.into()))
}

/// Another goal that uses the branch in the same repository
fn uses_branch(
    settings: &Settings,
    git: &Program,
    queue: &Queue,
    branch: &str,
    main: &Path,
) -> Result<Option<String>, String> {
    let here = Value::from(".");
    for goal in queue.goals() {
        let usual = || format!("{}{}", settings.kernel.branch_prefix, goal.id());
        let its = goal.get("branch");
        let its = if truthy(its) { text(its) } else { usual() };
        if matches!(goal.status(), Status::Done { .. }) || its != branch {
            continue;
        }
        let dir = text(alt(alt(goal.get("repo"), goal.get("cwd")), &here));
        if main_of(git, &dir)?.as_deref() == Some(main) {
            return Ok(Some(goal.id().into()));
        }
    }
    Ok(None)
}

/// The agent to take over
struct Taken {
    agent: AdoptedAgent,
    found: FoundAgent,
}

/// Find the agent, and make sure that it is free and works in the worktree.
fn find_agent(
    git: &Program,
    handover: &dyn Handover,
    queue: &Queue,
    target: &str,
    name: &str,
    worktree: Option<&Path>,
) -> Result<Taken, Failure> {
    let found = handover.find(target).or_else(|mut why| {
        if handover.find(name).is_ok() {
            why += &format!(
                ". There is one named {name}. If that is the one you mean, use --agent {name}"
            );
        }
        told(format!("cannot find the agent {target}: {why}"))
    })?;
    let Some(pane) = found.pane.clone() else {
        return told(format!(
            "{} does not say in which pane the agent {target} is",
            handover.title()
        ));
    };
    let old = found.name.as_deref().unwrap_or_default();
    let mut goals = queue.goals().iter();
    if let Some(goal) = goals.find(|goal| agent_name(goal.id()) == old) {
        let id = goal.id();
        return told(format!("the agent {target} is the worker of the goal {id}"));
    }
    if !matches!(found.status, AgentStatus::Idle | AgentStatus::Done) {
        let status = &found.status;
        return told(format!(
            "the agent {target} is not free (status: {status}). Wait until it is idle"
        ));
    }
    let dir = found.dir.clone();
    let top = dir.as_ref().and_then(|dir| Repo { git, dir }.toplevel());
    if let Some(dir) = &dir {
        need_answers(git, dir)?;
    }
    let (Some(dir), true) = (&dir, top.is_some() && top.as_deref() == worktree) else {
        let shown = dir.map_or("an unknown directory".into(), |dir| {
            dir.to_string_lossy().into_owned()
        });
        return told(format!(
            "the agent {target} does not work in the worktree, but in {shown}"
        ));
    };
    Ok(Taken {
        agent: AdoptedAgent {
            pane,
            workdir: dir.to_string_lossy().into_owned(),
            old_name: found.name.clone().filter(|old| old != name),
        },
        found,
    })
}

/// Give the agent the name that pefleet looks for.
fn rename(
    handover: &dyn Handover,
    target: &str,
    pane: &str,
    name: &str,
    old: Option<&str>,
) -> Done {
    let Err(why) = handover.rename(pane, Some(name)) else {
        return Ok(());
    };
    // A missing answer does not mean that nothing happened.
    match handover.find(pane) {
        Ok(agent) if agent.name.as_deref() == Some(name) => Ok(()),
        Ok(_) => told(format!("cannot rename the agent {target}: {why}")),
        Err(_) => told(format!(
            "cannot rename the agent {target}: {why}. It is unknown whether the agent in the pane {pane} is called {name} now. The goal is not in the queue. To give the agent its name back: {}",
            handover.undo(pane, old)
        )),
    }
}

pub fn run(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let settings = &engine.settings;
    let wish = wish(settings, words)?;
    // Before git and the terminal are asked, because a goal that does not fit needs neither
    let fit = need_fit(
        settings,
        wish.fits,
        &format!("adopt {} ...", wish.id),
        "Not taken over.",
    )?;
    let at = position(&wish)?;
    let asked = asked(&wish)?;
    // What git is asked about the repositories has a limit. One of them can be on a disk that does not answer.
    let git = settings.git();
    let git = git.within(settings.git_limit, &scratch::temp_dir());
    let found = find(settings, &git, &wish, at);
    // What was made of a missing answer says nothing.
    need_answers(&git, &settings.goal_dir(wish.cwd)?)?;
    let found = found?;
    let mut goal = new_goal(&wish, &found)?;
    if let Some(fit) = &fit {
        goal.insert("fits".into(), json!(fit.reason));
    }
    let name = agent_name(wish.id);
    let worktree = found.worktree.as_deref();

    // From here on, nobody else can change the queue. The terminal and git are asked under the lock too, with a time
    // limit.
    let lock = engine.lock()?;
    let queue = lock.read()?;
    if queue.goal(wish.id).is_none() {
        unused(settings, wish.id)?;
    }
    let mut event = Event::Adopt {
        at,
        commit: found.tip.clone(),
        park: wish.park.map(String::from),
        note: wish.note.map(String::from),
        asked,
        agent: None,
        uses_place: match worktree {
            Some(place) => uses_place(settings, &git, &queue, place)?,
            None => None,
        },
        uses_branch: uses_branch(settings, &git, &queue, wish.branch, &found.main)?,
        goal,
    };
    // Would it work, as far as the queue is concerned? Nothing is written yet.
    let trial = decide(&queue, &event, &settings.kernel, now());
    let is_sound = !matches!(&trial, Err(refusal) if refusal.kind == Kind::Problems);
    if is_sound && let Event::Adopt { goal, .. } = &event {
        let alone = Queue::from_json(json!({"goals": [goal]}))?;
        let missing = files::missing(settings, alone.goals()).into_iter();
        let mut missing: Vec<String> = missing.map(|flaw| flaw.to_string()).collect();
        missing.extend(
            alone
                .goals()
                .first()
                .and_then(|goal| launch::refusal(settings, goal)),
        );
        if !missing.is_empty() {
            return told(missing.join("\n"));
        }
    }
    if let Err(refusal) = trial {
        return told(refusal.text);
    }

    let terminal = settings.terminal(backend(settings, &wish));
    let handover = terminal.as_ref().and_then(|terminal| terminal.handover());
    let mut taken = None;
    if let (Some(target), Some(handover)) = (wish.agent, handover) {
        let agent = find_agent(&git, handover, &queue, target, &name, worktree)?;
        taken = Some((target, agent));
    }
    // A worker that is there already would get the next step, whoever started it.
    if let Some(Ok(other)) = handover.map(|handover| handover.find(&name)) {
        let pane = taken.as_ref().map(|(_, taken)| taken.agent.pane.as_str());
        if pane.is_none() || other.pane.as_deref() != pane {
            let hint = format!(" (take it over with --agent {name}, or rename it)");
            let hint = if pane.is_none() { &hint } else { "" };
            return told(format!("there is an agent named {name} already{hint}"));
        }
    }

    // From here on, a signal must not leave the agent renamed without a goal.
    let deaf = Deaf::new();
    let mut renamed = None;
    if let (Some((target, taken)), Some(handover)) = (&taken, handover) {
        let (pane, old) = (&taken.agent.pane, taken.agent.old_name.as_deref());
        if taken.found.name.as_deref() != Some(&name) {
            rename(handover, target, pane, &name, old)?;
            renamed = Some((handover, pane.as_str(), old));
        }
        if let Event::Adopt { agent, .. } = &mut event {
            *agent = Some(taken.agent.clone());
        }
    }
    // Decide again, on the queue as it is now: asking the terminal took a while, and not everybody who writes to the
    // queue knows the lock.
    let settled = match engine.settle_in(&lock, &event, &mut |_| Ok(())) {
        Ok(settled) => settled,
        Err(refused) => {
            let (Failure::Told(why) | Failure::Lines(why)) = failure(refused) else {
                return told("cannot write the queue, so nothing was changed");
            };
            if let Some((handover, pane, old)) = renamed
                && let Err(not_back) = handover.rename(pane, old)
            {
                let was = old.map_or(String::new(), |old| format!("Its name was {old}. "));
                let undo = handover.undo(pane, old);
                return told(format!(
                    "cannot write the queue, and cannot give the agent its name back ({not_back}). The goal is not in the queue, but the agent in the pane {pane} is still called {name}. {was}Run: {undo}"
                ));
            }
            return told(format!(
                "cannot write the queue, so nothing was changed ({why})"
            ));
        }
    };
    drop(lock);
    drop(deaf);

    if let Some(fit) = &fit {
        keep_fit(settings, wish.id, fit, "adopt");
    }
    let queue = engine.follow(settled).map_err(failure)?;
    let agent = taken.as_ref().map(|(_, taken)| &taken.agent);
    let agent = agent.zip(handover);
    tell(settings, &git, &wish, &found, agent, &queue);
    Ok(())
}

/// What has become of it, and how to go back
fn tell(
    settings: &Settings,
    git: &Program,
    wish: &Wish,
    found: &Found,
    agent: Option<(&AdoptedAgent, &dyn Handover)>,
    queue: &Queue,
) {
    let (id, branch) = (wish.id, wish.branch);
    if let Some(goal) = queue.goal(id) {
        let (step, status) = (goal.step_label(), text(goal.get("status")));
        say(&format!("Adopted {id} at {step} ({status})"));
    }
    let short = |commit: &str| commit.chars().take(12).collect::<String>();
    let (tip, start, meant) = (short(&found.tip), short(&found.start), &found.meant);
    say(&format!(
        "  branch    {branch} at {tip}, from {start}, meant for {meant}"
    ));
    if let Some(worktree) = &found.worktree {
        let dir = worktree;
        let changes = match (Repo { git, dir }).hear_status() {
            Ok(changes) if changes.is_empty() => "",
            Ok(_) => " (has uncommitted changes)",
            Err(_) => " (git does not say whether it has uncommitted changes)",
        };
        say(&format!("  worktree  {}{changes}", worktree.display()));
    }
    let mut back = format!("To go back: {}", settings.command(&format!("rm {id}")));
    if let Some((agent, handover)) = agent {
        let name = agent_name(id);
        let old = agent.old_name.as_deref();
        say(&format!(
            "  agent     {} is now {name}",
            old.unwrap_or(&agent.pane)
        ));
        back += &format!(", then: {}", handover.undo(&name, old));
    }
    if wish.park.is_some()
        && queue.goal(id).is_some_and(|goal| {
            matches!(
                crate::facts::card_of(settings, goal),
                Ok(crate::facts::FoundCard::Missing)
            )
        })
    {
        let card = settings.command(&format!("card --goal {id} --commit {tip} FILE"));
        say(&format!(
            "No card for this parked goal. After reading the work, write one for inbox with {card}"
        ));
    }
    say(&back);
}
