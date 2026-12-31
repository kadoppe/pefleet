//! Manual add, Planned intake and continuations build and settle goals here.

mod from_card;
use std::path::{Path, PathBuf};

use pefleet_kernel::event::{Again, Spot};
use pefleet_kernel::json::{Map, get, items, text};
use pefleet_kernel::{Event, Queue};
use serde_json::{Value, json};

use super::planned;
use crate::drivers::git::Repo;
use crate::engine::{Engine, Failure, Refused, complain};
use crate::options::{
    CANNOT_PARSE, Done, Options, PROMPT_FILE, explained, failure, finish, keep_fit, need_fit,
    need_one_text, need_queue, read_pipeline, read_steps, separated, text_and_options, text_from,
    told, until_option, unused, with_terminals,
};
use crate::settings::Settings;
use crate::{files, issues, launch};

const ADD_USAGE: &str = "usage: add <id> <prompt>|--prompt-file FILE [--after a,b@STEP]... [--resources r,s]... [--timeout-min N] [--cwd DIR] [--base REF] [--branch NAME] [--agent-kind KIND] [--agent-args ARGS] [--artifact PATH]... [--copy PATH]... [--setup CMD] [--backend {{terminals}}] [--ask-person] [--theme NAME] [--purpose TEXT] [--first | --ahead-of ID] [--steps-file JSON | --pipeline NAME] [--from URL [--again [--after-plan]]] [--pr URL] [--fits REASON]";

/// What a person has typed behind `add`
pub(super) struct NewGoal {
    pub(super) goal: Map,
    pub(super) place: Option<Spot>,
    /// The address of the issue that it is made from
    from: Option<String>,
    pub(super) again: Again,
    /// Why it fits the policy, as given
    fits: Option<String>,
}

pub(super) fn new_goal(settings: &Settings, words: &[&str]) -> Result<NewGoal, Failure> {
    let (id, (written, options)) = match words {
        [id, rest @ ..] if !id.is_empty() && !id.starts_with('-') => (id, text_and_options(rest)),
        _ => return told(with_terminals(ADD_USAGE)),
    };
    if written == Some("") {
        return told(with_terminals(ADD_USAGE));
    }
    let (text, rest) = until_option(&words[1..]);
    need_one_text(settings, &["add", id], text, rest, "prompt")?;
    let mut from_file = None;
    let (mut after, mut resources, mut timeout) = (Vec::new(), Vec::new(), "null");
    let (mut cwd, mut base, mut backend) = ("", "", "");
    let (mut branch, mut agent_args, mut theme) = ("", "", "");
    let mut purpose = None;
    let mut agent_kind = None;
    let (mut steps, mut setup) = (Value::Null, None);
    let (mut artifacts, mut copy) = (Vec::new(), Vec::new());
    let (mut ask_person, mut place) = (false, None);
    let (mut from, mut again, mut fits) = (None, Again::default(), None);
    let mut review_of = "";
    let mut pull_request = None;
    let mut options = Options::of(options, ADD_USAGE);
    while let Some(option) = options.pop() {
        let simple = match option {
            PROMPT_FILE => {
                from_file = Some(options.value_of(option)?);
                continue;
            }
            "--timeout-min" => &mut timeout,
            "--cwd" => &mut cwd,
            "--base" => &mut base,
            "--backend" => &mut backend,
            "--branch" => &mut branch,
            "--agent-args" => &mut agent_args,
            "--review-of" => &mut review_of,
            "--purpose" => {
                let summary = options.value_of(option)?;
                pefleet_kernel::cards::check_purpose(summary)?;
                purpose = Some(summary);
                continue;
            }
            "--theme" => &mut theme,
            "--agent-kind" => {
                agent_kind = Some(options.value_of(option)?);
                continue;
            }
            "--after" => {
                after.extend(separated(options.value_of(option)?));
                continue;
            }
            "--resources" => {
                resources.extend(separated(options.value_of(option)?));
                continue;
            }
            "--artifact" => {
                artifacts.push(options.value_of(option)?);
                continue;
            }
            "--copy" => {
                copy.push(options.value_of(option)?);
                continue;
            }
            "--ask-person" => {
                ask_person = options.flag(option)?;
                continue;
            }
            "--first" | "--ahead-of" if place.is_some() => return told(with_terminals(ADD_USAGE)),
            "--first" | "--ahead-of" => {
                place = Some(options.spot(option)?);
                continue;
            }
            "--from" => {
                from = Some(options.value_of(option)?.to_string());
                continue;
            }
            "--again" => {
                again.again = options.flag(option)?;
                continue;
            }
            "--after-plan" => {
                again.after_plan = options.flag(option)?;
                continue;
            }
            "--pr" => {
                pull_request = Some(options.value_of(option)?);
                continue;
            }
            "--fits" => {
                fits = Some(options.value_of(option)?.to_string());
                continue;
            }
            "--setup" => {
                setup = Some(options.value_of(option)?);
                continue;
            }
            "--pipeline" | "--steps-file" => {
                let name = options.value_of(option)?;
                if !steps.is_null() {
                    return told("use either --pipeline or --steps-file");
                }
                steps = if option == "--pipeline" {
                    read_pipeline(settings, name)?
                } else {
                    read_steps(
                        settings,
                        &settings.here.join(name),
                        "step definitions",
                        name,
                    )?
                };
                continue;
            }
            _ => return options.unknown(option),
        };
        *simple = options.value_of(option)?;
    }
    if again.again && from.is_none() {
        return told("--again is for another goal from an issue, so it needs --from");
    }
    if agent_kind.is_some_and(|kind: &str| kind.trim().is_empty()) {
        return told("--agent-kind needs the name of an agent");
    }
    if again.after_plan && !again.again {
        return told(
            "--after-plan is for another goal after one that only planned the work, so it needs --again",
        );
    }
    if let Some(address) = pull_request {
        pull_request_here(settings, cwd, branch, address)?;
    }
    let Some(prompt) = text_from(settings, written, from_file, "prompt")? else {
        return told(with_terminals(ADD_USAGE));
    };
    let Ok(timeout) = serde_json::from_str::<Value>(timeout) else {
        return told(CANNOT_PARSE);
    };

    let mut goal = Map::new();
    let mut set = |key: &str, value: Value| {
        goal.insert(key.into(), value);
    };
    set("id", json!(id));
    set(
        "wait_id",
        json!(format!(
            "{}{}",
            crate::chain::random_digits()?,
            crate::chain::random_digits()?
        )),
    );
    if !review_of.is_empty() {
        if !review_of.starts_with("https://") || review_of.chars().any(char::is_whitespace) {
            return told("--review-of needs a single HTTPS URL");
        }
        set("review_of", json!(review_of));
    }
    if let Some(summary) = purpose {
        set("purpose", json!(summary));
    }
    set("prompt", json!(prompt));
    set("cwd", json!(settings.goal_dir(cwd)?.to_string_lossy()));
    set("after", json!(after));
    set("resources", json!(resources));
    set("status", json!("pending"));
    if !timeout.is_null() {
        set("timeout_min", timeout);
    }
    for (key, value) in [
        ("base", base),
        ("backend", backend),
        ("branch", branch),
        ("agent_kind", agent_kind.unwrap_or_default()),
        ("agent_args", agent_args),
        ("theme", theme),
    ] {
        if !value.is_empty() {
            set(key, json!(value));
        }
    }
    if !steps.is_null() {
        set("steps", steps);
    }
    if !copy.is_empty() {
        set("copy", json!(copy));
    }
    if let Some(setup) = setup {
        set("setup", json!(setup));
    }
    if !artifacts.is_empty() {
        set("done_when", json!({"artifacts": artifacts}));
    }
    if ask_person {
        set("ask_person", json!(true));
    }
    if let Some(address) = pull_request {
        set("pull_request", json!(address));
    }
    Ok(NewGoal {
        goal,
        place,
        from,
        again,
        fits,
    })
}

/// What `add` can tell about a pull request that a goal is to work on without asking GitHub: one address, and its
/// branch here, where it was when it was last fetched. The check `github/pr` finds out the rest.
fn pull_request_here(settings: &Settings, cwd: &str, branch: &str, address: &str) -> Done {
    if branch.is_empty() {
        return told("--pr needs --branch with the branch of that pull request");
    }
    if address.is_empty() || address.chars().any(char::is_whitespace) {
        return told("--pr takes one address on one line");
    }
    let git = settings.git();
    let dir = settings.goal_dir(cwd)?;
    let repo = Repo {
        git: &git,
        dir: &dir,
    };
    let fetch = format!("git fetch origin {branch}:{branch}");
    if !repo.has_branch(branch) {
        return told(format!(
            "the branch {branch} is not here. Fetch it first, for example: {fetch}"
        ));
    }
    let local = format!("refs/heads/{branch}");
    let Some(refs) = repo.refs(&[&local]) else {
        return told(format!("git does not answer about the branch {branch}"));
    };
    let Some(here) = refs.iter().find(|r| r.name == local) else {
        return Ok(());
    };
    // Only a remote-tracking branch says where the pull request was. Another local branch says nothing about it.
    let Some(remote) = here.upstream.strip_prefix("refs/remotes/") else {
        return Ok(());
    };
    let there = repo.commit(&here.upstream);
    if there.is_some_and(|there| there != here.commit) {
        return told(format!(
            "the branch {branch} is not where {remote} is. Bring it up to date first, for example: {fetch}"
        ));
    }
    Ok(())
}

pub(super) fn run(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    if let ["--from-card", name] = words {
        return from_card::run(engine, name);
    }
    if let ["--planned-next", rest @ ..] = words {
        return planned::next::add(engine, rest);
    }
    let NewGoal {
        mut goal,
        place,
        from,
        again,
        fits,
    } = new_goal(&engine.settings, words)?;
    let id = text(get(&Value::Object(goal.clone()), "id"));
    // Before the tracker is asked, because a goal that does not fit needs no issue
    let fits = need_fit(
        &engine.settings,
        fits.as_deref(),
        &format!("add {id} ..."),
        "Not added.",
    )?;
    if let Some(fit) = &fits {
        goal.insert("fits".into(), json!(fit.reason));
    }
    let mut remark = None;
    // The item is known only after find. A concurrent repeat may already
    // have left the queue by the time the issue check returns.
    let observed = if again.again {
        Some(engine.store.read()?.to_json()["taken"].take())
    } else {
        None
    };
    // Before the lock, because the tracker and the check can take their time
    if let Some(url) = from {
        let issue = issues::admitted(&engine.settings, &url, &id)?;
        goal.insert("from".into(), issue.from);
        remark = issue.remark;
    }
    let added = settle_add(engine, &id, goal, place, again, |before, after| {
        if let Some(observed) = &observed {
            let item = text(&after.goal(&id).expect("new goal").get("from")["item"]);
            if observed[&item] != before.to_json()["taken"][&item] {
                return told("issue history changed during add, check its goals first");
            }
        }
        Ok(())
    })?;
    // As soon as the goal is in the queue
    if let Some(fit) = fits {
        keep_fit(&engine.settings, &id, &fit, "add");
    }
    let first = first_in_repository(&engine.settings, &added.queue, &id);
    previous_reviews(&engine.settings, &added.queue, &id);
    let followed = engine.follow(added);
    // The goal is in the queue now, whatever came after that. Programs read the other output.
    if let Some(remark) = remark {
        complain(&remark);
    }
    if let Some(first) = first {
        complain(&first);
    }
    finish(engine, followed).map(drop)
}

pub(super) fn settle_add(
    engine: &Engine,
    id: &str,
    goal: Map,
    place: Option<Spot>,
    again: Again,
    mut before_write: impl FnMut(&Queue, &Queue) -> Done,
) -> Result<crate::engine::Settled, Failure> {
    // The goal is added and checked under one lock. Nothing is written if there is a problem.
    let mut files_exist = |before: &Queue, queue: &Queue| {
        unused(&engine.settings, id)?;
        let goal = queue.goal(id);
        let missing = files::missing(&engine.settings, goal).into_iter();
        let mut missing: Vec<String> = missing.map(|flaw| flaw.to_string()).collect();
        missing.extend(goal.and_then(|goal| launch::refusal(&engine.settings, goal)));
        if missing.is_empty() {
            return before_write(before, queue);
        }
        Err(Failure::Lines(missing.join("\n")))
    };
    let after: Vec<String> = items(goal.get("after").unwrap_or(&Value::Null))
        .iter()
        .map(text)
        .collect();
    let event = Event::Add {
        goal,
        place,
        again: again.again,
        after_plan: again.after_plan,
    };
    let added = engine.settle_checked(&event, &mut files_exist);
    let added = added.map_err(|refused| match refused {
        Refused::Failure(failure) => failure,
        refused => explained(&engine.settings, failure(refused), &after),
    })?;
    Ok(added)
}

/// What a person has to know if a goal works in a repository that neither the queue nor any other goal in it is in. Its
/// agent may not trust that folder yet. Goals that have left the queue are not known, so this is only a warning.
fn first_in_repository(settings: &Settings, queue: &Queue, id: &str) -> Option<String> {
    let repository = |dir: &Path| {
        let dir = settings.cwd.join(dir);
        let dir = dir.canonicalize().unwrap_or(dir);
        dir.ancestors()
            .find(|dir| dir.join(".git").exists())
            .map(PathBuf::from)
    };
    let here = repository(Path::new(queue.goal(id)?.text("cwd")?))?;
    let others = queue.goals().iter().filter(|other| other.id() != id);
    let mut dirs = others.filter_map(|other| other.text("cwd"));
    // The queue's own repository is where its home is. A home outside of one belongs to where pefleet works.
    let own = repository(&settings.home).or_else(|| repository(&settings.cwd));
    let known = own.as_ref() == Some(&here)
        || dirs.any(|dir| repository(Path::new(dir)).as_ref() == Some(&here));
    (!known).then(|| {
        format!(
            "{id} is the first goal of this queue in {}. If its agent does not trust that folder yet, it stops at that question as it starts, and {id} is parked. Trust it there once in the worker's terminal if you do, and use continue, or start the agent there once by hand before",
            here.display()
        )
    })
}

/// Match explicit review subjects and the exact older example. A URL in prose
/// or a goal that has only fetched the branch is insufficient.
fn previous_reviews(settings: &Settings, queue: &Queue, id: &str) {
    use std::fs;
    let Some(goal) = queue.goal(id) else { return };
    let subject = |g: &Map| {
        let field = |k: &str| g.get(k).and_then(Value::as_str);
        field("review_of")
            .or_else(|| field("pull_request"))
            .or_else(|| field("prompt")?.strip_prefix("Review "))
            .filter(|url| url.starts_with("https://") && url.bytes().all(|c| c.is_ascii_graphic()))
            .map(|url| url.trim_end_matches('/').to_ascii_lowercase())
    };
    let Some(url) = subject(goal.json()) else {
        return;
    };
    let goals = settings.home.join("goals");
    if goals.is_symlink() {
        return;
    }
    let Ok(entries) = fs::read_dir(goals) else {
        return;
    };
    let mut results = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        let Some(name) = dir.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name == id || dir.is_symlink() || files::goal_state_path(settings, name).is_err() {
            continue;
        }
        let saved;
        let previous = if let Some(live) = queue.goal(name) {
            live.json()
        } else {
            let path = dir.join("goal.json");
            if path.is_symlink() || !path.is_file() {
                continue;
            }
            let Some(record) = fs::read(path)
                .ok()
                .and_then(|b| serde_json::from_slice::<Map>(&b).ok())
            else {
                continue;
            };
            saved = record;
            &saved
        };
        if previous.get("id").and_then(Value::as_str) != Some(name)
            || !matches!(
                previous.get("status").and_then(Value::as_str),
                Some("gate" | "done")
            )
        {
            continue;
        }
        let Some(steps) = previous.get("steps").and_then(Value::as_array) else {
            continue;
        };
        let Some(review) = steps.iter().position(|step| {
            step["name"] == "review"
                && items(&step["done_when"]["artifacts"])
                    .iter()
                    .any(|artifact| artifact == "{{state}}/review.md")
        }) else {
            continue;
        };
        if previous
            .get("step")
            .and_then(Value::as_u64)
            .is_none_or(|step| step <= review as u64)
        {
            continue;
        }
        let report = dir.join("review.md");
        if report.is_symlink()
            || !report.is_file()
            || !fs::read_to_string(&report).is_ok_and(|s| !s.trim().is_empty())
        {
            continue;
        }
        let declared = subject(previous);
        if declared.as_ref().is_some_and(|u| u != &url) {
            continue;
        }
        let commit = if let Some((bound, commit)) = crate::follow::review_history(settings, &dir) {
            if !bound.eq_ignore_ascii_case(&url) {
                continue;
            }
            format!(" at {commit}")
        } else if declared.is_some() {
            " (commit unverified)".into()
        } else {
            continue;
        };
        results.push((
            previous
                .get("done_at")
                .or_else(|| previous.get("gate_since"))
                .and_then(Value::as_i64),
            format!(
                "Earlier local review by {name}{commit}: {}",
                report.display()
            ),
        ));
    }
    results.sort();
    for (_, line) in results.into_iter().rev() {
        complain(&line)
    }
}
