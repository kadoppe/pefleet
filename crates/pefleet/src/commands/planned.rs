//! Owner-authorized intake. Only the daemon acts on scans. Preview shares the inventory,
//! identity checks and trust decision, but runs no project check and settles no event.
use super::*;
use crate::launch;
use crate::options::{need_fit, read_pipeline};
use crate::{
    issue_check,
    tracker::{self, Row, Selection},
};
use pefleet_kernel::issues::{Issue, admit};
use pefleet_kernel::json::{Map, items};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

mod follow_up;
mod names;
pub(super) fn brief(issue: &Issue, id: &str) -> Result<String, Problem> {
    names::request(issue, &names::title(&issue.title), id)
}
pub(super) mod next;
mod report;
pub(super) mod sync;

type Problem = &'static str;
const CONFIG: &str = "planned.json";

#[derive(serde::Deserialize, serde::Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Binding {
    enabled: bool,
    #[serde(flatten)]
    selection: Selection,
    policy: String,
    fits: String,
    pipeline: String,
}

fn private(settings: &Settings, name: impl AsRef<Path>) -> std::io::Result<String> {
    use std::io::Read;
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(settings.home.join(name))?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("expected a regular file"));
    }
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    Ok(text)
}

fn binding(settings: &Settings) -> Result<Option<Binding>, Problem> {
    let data = match private(settings, CONFIG) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("cannot read planned.json"),
    };
    let binding: Binding =
        serde_json::from_str(&data).map_err(|_| "check the keys and types in planned.json")?;
    let b = &binding.selection;
    if [&b.project, &b.repository, &b.field, &b.option]
        .iter()
        .any(|id| id.is_empty() || !id.bytes().all(|c| c.is_ascii_graphic()))
    {
        return Err("check the project, repository, field and option IDs");
    }
    Ok(Some(binding))
}

pub(super) fn job(settings: &Settings) -> Option<rounds::Intake> {
    let initial = binding(settings);
    let intake = !initial
        .as_ref()
        .is_ok_and(|b| b.as_ref().is_none_or(|b| !b.enabled));
    let mut mirror = sync::Mirror::new(settings);
    if !intake && mirror.is_none() {
        return None;
    }
    let mut due = 0;
    Some(Box::new(move |engine| {
        if ready(engine).is_err() {
            return 300;
        }
        if let Some(job) = &mut mirror {
            job.baseline(engine);
        }
        if intake && now() >= due {
            due = now() + 300;
            let scan = match &initial {
                Ok(Some(b)) => {
                    next::record_context(engine, b);
                    scan(engine, b, false)
                }
                _ => Scan::failed("repair planned.json and restart the daemon"),
            };
            if ready(engine).is_ok() {
                report::publish(engine, &scan);
            }
        }
        if let Some(job) = &mut mirror {
            job.run(engine);
            1
        } else {
            300
        }
    }))
}

pub(super) fn preview(engine: &Engine, args: &[&str]) -> Done {
    if let ["--planned", "--next", url, "--json"] = args {
        return next::preview(engine, url);
    }
    let (json, url) = match args {
        ["--planned"] => (false, None),
        ["--planned", "--url", url] => (false, Some(*url)),
        ["--planned", "--url", url, "--json"] => (true, Some(*url)),
        ["--planned", "--json"] | ["--json", "--planned"] => (true, None),
        _ => return told("usage: issues --planned [--url URL] [--json]"),
    };
    need_queue(engine)?;
    let b = binding(&engine.settings)
        .map_err(String::from)?
        .ok_or_else(|| String::from("stage planned.json first"))?;
    let identity = url
        .map(|url| tracker::preview_identity(&engine.settings, &b.selection, url))
        .transpose()?;
    let mut scan = scan(engine, &b, true);
    scan.header["daemon_settings_compared"] = json!(false);
    if let Some((item, url)) = identity {
        scan.rows.retain(|r| r["item"] == item && r["url"] == url);
        if scan.problem.is_none() && scan.rows.len() != 1 {
            return told("issue missing, changed or ambiguous in the current selection");
        }
    }
    if scan.header["preview_only"] == true
        && binding(&engine.settings).map_err(String::from)?.as_ref() != Some(&b)
    {
        return told("binding changed, repeat the preview");
    }
    report::show(&scan, json);
    if let Some(problem) = scan.problem {
        return told(problem);
    }
    Ok(())
}

impl Binding {
    fn unchanged(&self, s: &Settings) -> Result<(), Problem> {
        if binding(s)?.as_ref() != Some(self) {
            return Err("binding changed, restart the daemon");
        }
        if self.fits.trim().is_empty()
            || self.policy.trim().is_empty()
            || private(s, policy::POLICY).ok().as_ref() != Some(&self.policy)
        {
            return Err("check the owner reason and current policy.md against planned.json");
        }
        if !s.kernel.worktree {
            return Err("enable worktrees for the implementation pipeline");
        }
        if s.tracker_people.is_empty() {
            return Err("configure trusted tracker IDs");
        }
        Ok(())
    }

    /// Keep every step of the shipped local implementation pipeline. Local variants can
    /// add checks and resources without removing a safeguard or adding a publication step.
    fn steps(&self, s: &Settings) -> Result<Value, Problem> {
        let bad = "use quick-trunk or a local variant with the same steps and safeguards";
        let steps = read_pipeline(s, &self.pipeline).map_err(|_| bad)?;
        let base: Value =
            serde_json::from_str(include_str!("../../../../pipelines/quick-trunk.json"))
                .expect("shipped pipeline");
        if items(&steps).len() != items(&base).len() {
            return Err(bad);
        }
        for (step, standard) in items(&steps).iter().zip(items(&base)) {
            for (key, value) in standard.as_object().expect("step") {
                match key.as_str() {
                    "resources" | "checks"
                        if items(value).iter().all(|v| items(&step[key]).contains(v)) => {}
                    _ if step[key] == *value => {}
                    _ => return Err(bad),
                }
            }
            if step.as_object().ok_or(bad)?.keys().any(|k| {
                standard.get(k).is_none()
                    && !matches!(k.as_str(), "checks" | "resources" | "needs_review")
            }) || step["needs_review"] == false
            {
                return Err(bad);
            }
        }
        Ok(steps)
    }
}

#[derive(Default)]
struct Scan {
    header: Value,
    rows: Vec<Value>,
    problem: Option<Problem>,
    complete: bool,
}

impl Scan {
    fn failed(why: Problem) -> Self {
        Self {
            problem: Some(why),
            ..Self::default()
        }
    }
}

/// An earlier check cannot cover the time a tracker or issue check took.
fn ready(engine: &Engine) -> Result<(), Problem> {
    if engine.is_over() || engine.need_own_home().is_err() || engine.is_over() {
        return Err("scan interrupted, check the queue home");
    }
    Ok(())
}

fn inventory(
    engine: &Engine,
    b: &Binding,
    header: &mut Value,
    rows: &mut Vec<Row>,
    preview: bool,
) -> Result<(), Problem> {
    let mut seen = BTreeSet::new();
    let mut cursor = Value::Null;
    loop {
        ready(engine)?;
        let page =
            tracker::planned(&engine.settings, &b.selection, &cursor).map_err(|failure| {
                if preview && let Failure::Told(why) = failure {
                    complain(&crate::shown::visible(why.as_bytes()));
                }
                "incomplete scan, check tracker access and binding IDs"
            })?;
        // A preview-only answer must be self-contained. Never mix it with
        // admissible pages or use it to prepare a continuation.
        if page.preview_only {
            if !cursor.is_null()
                || !page.next.is_null()
                || !preview
                || page
                    .rows
                    .iter()
                    .any(|r| r.state != "unverified" || r.item.is_empty() || r.url.is_empty())
            {
                return Err("preview only, cannot verify complete edit history");
            }
            header["preview_only"] = json!(true);
        }
        let names = json!({"field":page.field,"option":page.option});
        if !cursor.is_null() && header["names"] != names {
            return Err("selection changed during scan");
        }
        header["names"] = names;
        rows.extend(page.rows);
        match page.next.as_str() {
            None if page.next.is_null() => return Ok(()),
            Some(c) if !c.is_empty() && seen.insert(c.to_owned()) => cursor = page.next,
            _ => return Err("incomplete scan, invalid or repeated tracker cursor"),
        }
    }
}

fn scan(engine: &Engine, b: &Binding, preview: bool) -> Scan {
    let s = &engine.settings;
    let mut scan = Scan {
        header: json!({"type":"binding","binding":b.selection,"pipeline":b.pipeline,"enabled":b.enabled}),
        ..Scan::default()
    };
    let mut rows = Vec::new();
    let prepared = b.unchanged(s).and_then(|()| b.steps(s));
    scan.header["policy_matches"] =
        json!(private(s, policy::POLICY).as_ref().ok() == Some(&b.policy));
    let listed = inventory(engine, b, &mut scan.header, &mut rows, preview);
    scan.complete = listed.is_ok();
    let preview_only = scan.header["preview_only"] == true;
    scan.problem = if preview_only {
        listed.err()
    } else {
        listed.err().or_else(|| prepared.as_ref().err().copied())
    };
    let queue = if preview {
        engine
            .store
            .read()
            .ok()
            .filter(|q| q.check_usable().is_ok())
    } else {
        engine.look()
    };
    let mut history = queue.as_ref().and_then(|q| History::of(q, s).ok());
    if history.is_none() {
        scan.problem = Some("check queue and taken history");
    }
    let mut entries = BTreeMap::new();
    let mut duplicates = BTreeSet::new();
    for row in rows {
        if let Some(previous) = entries.insert(row.entry.clone(), row.clone())
            && previous != row
        {
            duplicates.insert(row.entry.clone());
            scan.complete = false;
            scan.problem = Some("conflicting versions of a project entry");
        }
    }
    let mut items = BTreeSet::new();
    let mut urls = BTreeSet::new();
    let mut conflicts = BTreeSet::new();
    for row in entries.values() {
        if !row.item.is_empty() && !items.insert(&row.item) {
            conflicts.insert(&row.item);
        }
        if !row.url.is_empty() && !urls.insert(&row.url) {
            conflicts.insert(&row.url);
        }
    }
    for row in entries.values() {
        if engine.is_over() {
            scan.complete = false;
            scan.problem = Some("scan interrupted");
            break;
        }
        let mut result = json!({"type":"entry","entry":row.entry,"item":row.item,"url":row.url,"kind":row.state,"goal":""});
        let taken = history.as_ref().and_then(|h| h.taken.get(&row.item));
        if let Some((id, by)) = taken {
            result["goal"] = json!(id);
            result["by"] = json!(by);
        } else if let Some(Some(id)) = history.as_ref().and_then(|h| h.linked.get(&row.item)) {
            result["goal"] = json!(id);
        }
        let mut progress = preview.then(Vec::new);
        let outcome = if duplicates.contains(&row.entry)
            || conflicts.contains(&row.item)
            || conflicts.contains(&row.url)
        {
            Err("ambiguous entries, check the board")
        } else if taken.is_some() {
            Ok("taken")
        } else if let Some(why) = scan.problem {
            Err(why)
        } else if preview_only {
            Err("preview only, cannot verify complete edit history")
        } else if row.state != "issue" {
            match row.state.as_str() {
                "foreign" | "draft" | "pull request" | "archived" => Ok("out of scope"),
                _ => Err("unknown entry, check tracker access"),
            }
        } else if let (Some(h), Ok(steps)) = (&mut history, &prepared) {
            if let Some(passed) = &mut progress {
                passed.push("selection");
            }
            h.free(row)
                .and_then(|()| process(engine, b, row, h, steps, progress.as_mut(), &mut result))
        } else {
            Err("cannot check admission")
        };
        match outcome {
            Ok(state) => result["state"] = json!(state),
            Err(why) => {
                result["state"] = json!("blocked");
                result["reason"] = json!(why);
            }
        }
        if let Some(passed) = progress {
            result["eligibility"] =
                report::eligibility(&result["state"], passed, s.issue_check.is_some());
        }
        scan.rows.push(result);
    }
    if !preview_only && scan.complete && scan.problem.is_none() {
        follow_up::inspect(engine, b, &entries, &mut scan, preview);
    }
    scan
}

/// Include links that predate the taken record and conflicts with reused goal names.
#[derive(Default)]
struct History {
    taken: BTreeMap<String, (String, String)>,
    urls: BTreeSet<String>,
    ids: BTreeSet<String>,
    linked: BTreeMap<String, Option<String>>,
    branches: BTreeSet<String>,
    local: Option<names::Local>,
}

impl History {
    fn of(queue: &Queue, s: &Settings) -> Result<Self, String> {
        let mut h = Self::default();
        let record = queue.to_json();
        for taken in queue.taken()? {
            if taken.goals.is_empty() {
                return Err("empty taken record".into());
            }
            h.taken.insert(
                taken.item.into(),
                (taken.goals[0].goal.into(), taken.in_words()),
            );
            if let Some(url) = record["taken"][taken.item]["url"].as_str() {
                h.urls.insert(url.into());
            }
            h.ids.extend(taken.goals.iter().map(|t| t.goal.to_owned()));
        }
        for g in queue.goals() {
            h.ids.insert(g.id().into());
            h.branches.insert(launch::branch_of(s, Some(g), g.id()));
            h.branches.extend(g.other_branches());
            let from = g.get("from");
            if let Some(item) = from["item"].as_str() {
                h.linked
                    .entry(item.into())
                    .and_modify(|id| *id = None)
                    .or_insert_with(|| Some(g.id().into()));
                h.urls.insert(text(&from["url"]));
            }
        }
        Ok(h)
    }

    fn free(&self, row: &Row) -> Result<(), Problem> {
        if self.linked.contains_key(&row.item) || self.urls.contains(&row.url) {
            return Err("issue link conflicts with queue history");
        }
        Ok(())
    }
}

fn process(
    engine: &Engine,
    b: &Binding,
    row: &Row,
    history: &mut History,
    steps: &Value,
    mut preview: Option<&mut Vec<&'static str>>,
    result: &mut Value,
) -> Result<&'static str, Problem> {
    let s = &engine.settings;
    if let Some(passed) = &mut preview {
        passed.push("history");
    }
    ready(engine)?;
    b.unchanged(s)?;
    let reason = format!("{} ({})", b.fits.trim(), row.url);
    let fit = need_fit(s, Some(&reason), "add", "Not added.")
        .ok()
        .flatten()
        .filter(|f| f.policy)
        .ok_or("check policy.md")?;
    if let Some(passed) = &mut preview {
        passed.push("policy");
    }
    let read = || {
        ready(engine)?;
        tracker::current(s, &b.selection, row)
            .map_err(|_| "recheck membership, issue identity and tracker access")
    };
    let (issue, snapshot) = read()?;
    if !issue.open {
        return Ok("closed");
    }
    if let Some(passed) = &mut preview {
        passed.push("current_issue");
    }
    admit(&issue, &s.tracker_people)
        .map_err(|_| "check trusted author, acceptance and later edits")?;
    if let Some(passed) = &mut preview {
        passed.push("trust");
    }
    let title = names::title(&issue.title);
    if history.local.is_none() {
        history.local = Some(names::Local::read(s, &history.branches)?);
    }
    let local = history.local.as_ref().expect("read above");
    let chosen = local.choose(s, &history.ids, &title, &issue)?;
    let id = chosen.as_str();
    let prompt = names::request(&issue, &title, id)?;
    let mut new = add::new_goal(
        s,
        &[
            id,
            "Planned issue",
            "--pipeline",
            &b.pipeline,
            "--ask-person",
        ],
    )
    .map_err(|_| "check pipeline and working directory")?;
    if new.goal.get("steps") != Some(steps) {
        return Err("pipeline changed during scan");
    }

    if let Some(passed) = preview {
        passed.push("goal");
        result["goal"] = json!(id);
        history.ids.insert(chosen);
        return Ok("eligible");
    }
    let advisory = checked(engine, b, row, &issue, &snapshot)?;
    ready(engine)?;
    if b.steps(s)? != *steps {
        return Err("home or pipeline changed");
    }
    new.goal.insert("project_entry".into(), json!(row.entry));
    new.goal.insert("prompt".into(), json!(prompt));
    new.goal.insert("fits".into(), json!(fit.reason));
    new.goal
        .insert("from".into(), json!({"item":issue.item,"url":issue.url}));
    // A manual add may have won while the issue check ran, even if its
    // state directory or branch prevents us from reaching settle_add.
    let mut refused = |why| {
        if let Some(q) = engine.look()
            && let Ok(taken) = q.taken()
            && let Some(winner) = taken.iter().find(|t| t.item == row.item)
            && let Some(first) = winner.goals.first()
        {
            result["by"] = json!(winner.in_words());
            result["goal"] = json!(first.goal);
            history
                .ids
                .extend(winner.goals.iter().map(|g| g.goal.to_owned()));
            return Ok("taken");
        }
        Err(why)
    };
    if !names::Local::read(s, &history.branches)?.free(s, id)? {
        return refused("goal name occupied during scan");
    }
    let added = add::settle_add(engine, id, new.goal, new.place, new.again, |_, after| {
        b.unchanged(s).map_err(String::from)?;
        if engine.is_over() {
            return told("stopped");
        }
        // Include a different item that was taken and cleaned while the remote reads ran.
        for taken in after.taken()? {
            if taken.item != row.item && taken.goals.iter().any(|g| g.goal == id) {
                return told("goal name was used for another issue");
            }
        }
        let record = after.to_json();
        if record["taken"].as_object().is_some_and(|all| {
            all.iter()
                .any(|(item, v)| *item != row.item && v["url"] == row.url)
        }) {
            return told("issue address was used for another item");
        }
        // The candidate already appears in this tentative queue.
        for g in after.goals().iter().filter(|g| g.id() != id) {
            let from = g.get("from");
            if from["item"] == row.item || from["url"] == row.url {
                return told("conflicting issue link");
            }
        }
        Ok(())
    });
    let Ok(added) = added else {
        return refused("add refused, check binding, policy, goal files and queue");
    };
    result["goal"] = json!(id);
    history.ids.insert(chosen.clone());
    let kept = policy::keep(s, id, &fit.reason, fit.policy, "add", now());
    finish(engine, engine.follow(added))
        .map_err(|_| "added, check daemon log for follow-up failure")?;
    kept.map_err(|_| "added, check fits.jsonl write permissions")?;
    Ok(if advisory {
        "added with issue check advice"
    } else {
        "added"
    })
}

/// Both routes require a working check and a second bound tracker read.
fn checked(
    engine: &Engine,
    b: &Binding,
    row: &Row,
    issue: &Issue,
    snapshot: &Value,
) -> Result<bool, Problem> {
    let s = &engine.settings;
    ready(engine)?;
    if let Some(name) = &s.issue_check {
        issue_check::program(s, name).map_err(|_| "missing issue check")?;
    }
    let advisory = match issue_check::look(s, issue) {
        Ok((pefleet_kernel::Answer::Fine, _)) => false,
        Ok((pefleet_kernel::Answer::Fix, _)) => true,
        Ok((pefleet_kernel::Answer::Person, _)) => {
            return Err("project issue check refused, review the issue");
        }
        _ => return Err("issue check failed, check configuration"),
    };
    ready(engine)?;
    let (current, again) = tracker::current(s, &b.selection, row)
        .map_err(|_| "recheck membership, issue identity and tracker access")?;
    if snapshot != &again || admit(&current, &s.tracker_people).is_err() {
        return Err("issue changed during admission");
    }
    Ok(advisory)
}
