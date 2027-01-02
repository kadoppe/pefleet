//! Explicit inbox decisions. Only the view makes an offer into a request.
//! The queue's approval is the receipt for landing. A test has no such receipt,
//! so reserve its single invocation before starting the program.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use pefleet_kernel::cards::{Card, Fit, Stop};
use pefleet_kernel::event::{INBOX, Stop as Gate};
use pefleet_kernel::json::items;
use pefleet_kernel::review::Change;
use pefleet_kernel::{Event, Goal, Origin, Status};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cards::{Cards, Place};
use crate::drivers::git::is_full;
use crate::drivers::program::{End, Program, Run};
use crate::engine::{Engine, now};
use crate::facts::{self, At};
use crate::queues::fingerprint;
use crate::reviews::{self, How};
use crate::settings::Settings;
use crate::{files, verdicts};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) enum Action {
    Land,
    Retry,
}

#[derive(PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Offer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    saved_at: Option<Value>,
    action: Action,
    goal: String,
    step: String,
    since: i64,
    commit: String,
    scope: String,
    card: Card,
    reviews: Value,
    program: String,
    contents: String,
    tool: String,
}

impl Offer {
    fn at(&self) -> At<'_> {
        At {
            goal: &self.goal,
            gate: &self.step,
            since: self.since,
        }
    }
    fn name(&self) -> String {
        name(self.at())
    }
    fn via(&self) -> String {
        format!("verdict:inbox-{}", self.name())
    }
    fn pending(&self, s: &Settings) -> PathBuf {
        dir(s).join(format!("{}.json", self.name()))
    }
    fn result(&self, s: &Settings) -> PathBuf {
        self.pending(s).with_extension(match self.action {
            Action::Retry => "test.result",
            Action::Land => "land.result",
        })
    }
}

fn dir(s: &Settings) -> PathBuf {
    s.home.join("inbox-actions")
}

fn name(at: At) -> String {
    fingerprint(json!([at.goal, at.gate, at.since]).to_string().as_bytes())
}

pub(crate) fn pending(s: &Settings, at: At) -> bool {
    dir(s).join(format!("{}.json", name(at))).exists()
}

// All ordinary inbox writers also hold the cards lock.
fn competing(s: &Settings, o: &Offer) -> bool {
    verdicts::Files::of(&s.verdicts).waiting(o.at()).is_some()
        || verdicts::pending(&s.verdicts)
            .iter()
            .any(|(id, stop)| id == &o.goal && stop.gate == o.step && stop.since == o.since)
}

fn runner(s: &Settings, goal: &Goal) -> Option<(String, String)> {
    let name = s.inbox_test();
    let path = Path::new(&name);
    if !path.is_absolute()
        || !files::is_executable(path)
        || !path.is_file()
        || s.sandbox().is_some_and(|sandbox| !sandbox.holds(path))
    {
        return None;
    }
    let real = path.canonicalize().ok()?;
    for key in ["repo", "worktree"] {
        if real.starts_with(Path::new(goal.text(key)?).canonicalize().ok()?) {
            return None;
        }
    }
    Some((name, fingerprint(&fs::read(real).ok()?)))
}

// Only the shipped local final step. A step called land may do anything.
fn local(s: &Settings, g: &Goal) -> Option<(String, String)> {
    let steps = items(g.get("steps"));
    let land = steps.last()?;
    let mut standard: Value =
        serde_json::from_str(include_str!("../../../pipelines/quick-trunk.json")).ok()?;
    // Older queues and overlays keep the same landing protections without the rewind.
    if land.get("repair_to").is_none() {
        standard[3].as_object_mut()?.remove("repair_to");
    }
    if land != &standard[3] || g.text("target")?.is_empty() {
        return None;
    }
    let mut contents = Vec::new();
    for (kind, name) in files::references(land) {
        let path = files::find(s, kind, &name)?;
        if path != s.dir.join(kind).join(name) {
            return None;
        }
        contents.push(fingerprint(&fs::read(path).ok()?));
    }
    Some((g.text("target")?.into(), contents.join("-")))
}

fn offer(
    s: &Settings,
    g: &Goal,
    card: &Card,
    tip: &str,
    files: &str,
    action: Action,
) -> Result<Offer, &'static str> {
    let stop = "Needs a manual gate ready for local landing.";
    let step = g.step_name();
    let since = Stop::of(g).and_then(|s| s.since).ok_or(stop)?;
    let at = At {
        goal: g.id(),
        gate: &step,
        since,
    };
    if !is_full(tip)
        || card.commit.as_deref() != Some(tip)
        || card.goal.as_deref() != Some(g.id())
        || !card.answers.is_empty()
        || card.to.is_some()
        || card.report.is_some()
        || card.fit(Some(g), Some(tip), Some(files)) != Fit::Now
    {
        return Err("Needs an unanswered card for the current work.");
    }
    if !g.allows_inbox_action(action == Action::Land) {
        return Err(stop);
    }
    let gate = matches!(g.status(), Status::Gate { .. });
    let current = items(g.get("steps")).get(g.step_idx()).ok_or(stop)?;
    let history = reviews::of_stop(s, at);
    if history.iter().any(|r| r.is_open) || !reviews::with_comments(&history).is_empty() {
        return Err("Finish open reviews and resolve comments.");
    }
    if action == Action::Land || g.needs_review(&s.kernel) {
        let review = "Review the whole change at this commit.";
        let last = history.last().ok_or(review)?;
        if !last.ended(How::Nothing)
            || last.record.subject.to != tip
            || last.record.subject.part.is_some()
            || last.record.tool != reviews::tool_name(s)
        {
            return Err(review);
        }
    }
    let (program, contents) = match action {
        Action::Land if gate => {
            local(s, g).ok_or("Needs the shipped local land step and target.")?
        }
        Action::Retry
            if gate
                || (matches!(g.status(), Status::Park { .. })
                    && step == "suite"
                    && current["prompt_file"] == "suite.md") =>
        {
            runner(s, g).ok_or("No test runner.")?
        }
        _ => return Err(stop),
    };
    let records: Vec<_> = history.iter().map(|r| json!([r.dir, r.record])).collect();
    Ok(Offer {
        saved_at: None,
        action,
        goal: g.id().into(),
        step,
        since,
        commit: tip.into(),
        scope: fingerprint(
            json!([g.json(), files, g.needs_review(&s.kernel)])
                .to_string()
                .as_bytes(),
        ),
        card: card.clone(),
        reviews: json!(records),
        program,
        contents,
        tool: s.review_tool(),
    })
}

pub(crate) fn show(s: &Settings, g: &Goal, card: &Card, tip: &str, files: &str, entry: &mut Value) {
    if entry["answered"].is_object() {
        entry["land_unavailable"] = "Already answered.".into();
        return;
    }
    if let Some(since) = Stop::of(g).and_then(|stop| stop.since)
        && pending(
            s,
            At {
                goal: g.id(),
                gate: &g.step_name(),
                since,
            },
        )
    {
        entry["action_note"] =
            "Action pending. Use a to write a correction before execution.".into();
        entry["land_unavailable"] = "Action pending. Text corrects it before execution.".into();
        for key in ["yes", "no", "ask"] {
            entry["keys"][key] = false.into();
        }
        return;
    }
    for (key, action) in [("land", Action::Land), ("retry", Action::Retry)] {
        match offer(s, g, card, tip, files, action) {
            Ok(o) => {
                let path = o.pending(s);
                if !(action == Action::Retry && path.with_extension("spent").exists())
                    && !o.result(s).exists()
                {
                    entry["keys"][key] = true.into();
                    entry[key] = json!(o);
                } else if action == Action::Land {
                    entry["land_unavailable"] = "Action already processed.".into();
                }
            }
            Err(why) if action == Action::Land => entry["land_unavailable"] = why.into(),
            Err(_) => {}
        }
    }
}

fn unchanged(s: &Settings, o: &Offer, g: &Goal) -> bool {
    offer(s, g, &o.card, &o.commit, &facts::artifacts(s, g), o.action)
        .map(|mut current| {
            current.saved_at.clone_from(&o.saved_at);
            current
        })
        .as_ref()
        == Ok(o)
}

fn checked<'a>(
    s: &Settings,
    cards: &'a Cards,
    entry: &Value,
    action: Action,
) -> Result<(Offer, crate::cards::Locked<'a>), String> {
    let key = match action {
        Action::Land => "land",
        Action::Retry => "retry",
    };
    let o: Offer =
        serde_json::from_value(entry[key].clone()).map_err(|_| "No such action here.")?;
    let changed = "The stop or evidence changed. Nothing recorded.";
    s.check_home()?;
    let q = s.store().read()?;
    let g = q.goal(&o.goal).ok_or(changed)?;
    if o.action != action || !unchanged(s, &o, g) || facts::hear_branch_tip(s, g)? != o.commit {
        return Err(changed.into());
    }
    if action == Action::Land {
        let known = reviews::known(s, g);
        if known.change == Change::Silent {
            return Err("Git did not answer. Cannot verify the review.".into());
        }
        if !reviewed(&known, &o.commit) {
            return Err("Review the whole change against the usual base.".into());
        }
        if !clean(s, g, &o.commit) {
            return Err("Needs a clean worktree at the reviewed commit.".into());
        }
    }
    let held = cards.lock(|| true)?;
    if crate::daemon::running(&s.home).is_none() {
        return Err("Start the daemon before recording an action.".into());
    }
    if cards.look(&o.card)?.as_ref() != Some(&o.card) || competing(s, &o) {
        return Err(changed.into());
    }
    s.check_home()?;
    let path = o.pending(s);
    if path.exists()
        || (action == Action::Retry && path.with_extension("spent").exists())
        || o.result(s).exists()
    {
        return Err("This action was already recorded.".into());
    }
    Ok((o, held))
}

pub(crate) fn preview_land(s: &Settings, cards: &Cards, entry: &Value) -> Result<(), String> {
    checked(s, cards, entry, Action::Land).map(drop)
}

pub(crate) fn record(
    s: &Settings,
    cards: &Cards,
    entry: &Value,
    action: Action,
) -> Result<Value, String> {
    let (mut o, _held) = checked(s, cards, entry, action)?;
    files::create_dir(&dir(s))?;
    o.saved_at = (action == Action::Land).then(|| json!(now()));
    save(&o.pending(s), &json!(o)).map_err(|e| e.to_string())?;
    Ok(json!({"said":"Recorded for the next round. Write a correction before it runs to cancel."}))
}

fn save(path: &Path, value: &Value) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(value.to_string().as_bytes())?;
    fs::rename(tmp, path)
}

pub(crate) fn reports(s: &Settings, since: i64) -> Vec<(i64, Card)> {
    fs::read_dir(dir(s))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension()? != "result" {
                return None;
            }
            let (at, card): (i64, Card) = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
            (at >= since).then_some((at, card))
        })
        .collect()
}

pub(crate) fn waiting(s: &Settings) -> bool {
    fs::read_dir(dir(s))
        .into_iter()
        .flatten()
        .flatten()
        .any(|f| f.path().extension().is_some_and(|ext| ext == "json"))
}

pub(crate) fn apply(engine: &Engine) {
    let s = &engine.settings;
    let Ok(entries) = fs::read_dir(dir(s)) else {
        return;
    };
    let (Ok(cards), Ok(place)) = (Cards::of(s.given.as_ref()), Place::of(s)) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "json")
            || engine.is_over()
            || !entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            continue;
        }
        let Ok(file) = fs::File::open(&path) else {
            continue;
        };
        if crate::flock::flock(&file, libc::LOCK_EX | libc::LOCK_NB).is_err() {
            continue;
        }
        let Ok(o) = serde_json::from_reader::<_, Offer>(&file) else {
            continue;
        };
        if o.pending(s) != path
            || place.home.is_none()
            || place.home != o.card.home
            || !engine.has_own_home()
        {
            continue;
        }
        let result = o.result(s);
        if !result.exists() {
            let Some(message) = apply_one(engine, &cards, &o) else {
                continue;
            };
            if engine.is_over() {
                return;
            }
            let mut card = o.card;
            card.report = Some(format!("{} at {}. {message}", o.goal, o.commit));
            card.name = format!(
                "{}-{}-{}",
                o.goal,
                if o.action == Action::Land {
                    "land"
                } else {
                    "test"
                },
                o.since
            );
            card.goal = None;
            card.stop = None;
            if save(&result, &json!([now(), card])).is_err() {
                continue;
            }
        }
        let _ = fs::remove_file(path);
    }
}

fn clean(s: &Settings, g: &Goal, commit: &str) -> bool {
    facts::changes(s, g) == Some(0) && facts::head(s, g) == commit
}

fn reviewed(known: &pefleet_kernel::review::Reviews, commit: &str) -> bool {
    known.change == Change::Some
        && known
            .whole
            .as_ref()
            .is_some_and(|r| r.commit == commit && !r.comments && r.base.is_none())
}

fn apply_one(engine: &Engine, cards: &Cards, o: &Offer) -> Option<String> {
    let s = &engine.settings;
    let path = o.pending(s);
    let refused = || Some("Action refused. Check the stop, card, commit, review and scope.".into());
    if o.action == Action::Retry && path.with_extension("spent").exists() {
        return Some("Test already reserved. Result unknown. Check before proceeding.".into());
    }
    let q = engine.read().ok()?;
    let Some(g) = q.goal(&o.goal) else {
        return refused();
    };
    let approved = "Local landing approved. The normal landing checks still apply.";
    if o.action == Action::Land
        && items(g.get("approvals"))
            .iter()
            .any(|a| a["via"] == o.via())
    {
        return Some(approved.into());
    }
    if !g.allows_inbox_action(o.action == Action::Land) || !facts::is_stopped_at(g, o.at()) {
        return refused();
    }
    let known = if o.action == Action::Land || g.needs_review(&s.kernel) {
        let known = reviews::known(s, g);
        if !reviewed(&known, &o.commit) {
            return refused();
        }
        Some(known)
    } else {
        None
    };
    let scratch = if o.action == Action::Retry {
        let scratch = crate::scratch::Scratch::new("inbox-test").ok()?;
        // Never resolve the configured pathname a second time at exec.
        let copy = scratch.path().join("test");
        let Some((source, contents)) = runner(s, g) else {
            return refused();
        };
        if contents != o.contents
            || fs::copy(source, &copy).is_err()
            || fingerprint(&fs::read(copy).ok()?) != o.contents
        {
            return refused();
        }
        Some(scratch)
    } else {
        None
    };
    let review_lock = reviews::lock_reviews(s, &o.goal).ok()?;
    if !clean(s, g, &o.commit)
        || facts::hear_branch_tip(s, g).ok().as_ref() != Some(&o.commit)
        || !unchanged(s, o, g)
    {
        return refused();
    }
    let lock = engine.lock_now().ok()?;
    let held = cards.lock(|| true).ok()?;
    let current = lock.read().ok()?;
    if engine.is_over() || !path.exists() || o.result(s).exists() {
        return None;
    }
    if current.check_usable().is_err()
        || current.goal(&o.goal) != Some(g)
        || cards.look(&o.card).ok().flatten().as_ref() != Some(&o.card)
        || !unchanged_reviews(s, o)
        || competing(s, o)
    {
        return refused();
    }
    match o.action {
        Action::Land => {
            let event = Event::Approve {
                goal: o.goal.clone(),
                seen: None,
                by: Origin {
                    source: INBOX.into(),
                    via: o.via(),
                },
                text: String::new(),
                stop: Some(Gate {
                    gate: o.step.clone(),
                    since: o.since.into(),
                    commit: Some(o.commit.clone()),
                }),
                commit: o.commit.clone(),
                reviews: known,
                whole_issue: None,
                without_review: false,
            };
            let result =
                engine.settle_inbox_in(&lock, &event, o.saved_at.as_ref().and_then(Value::as_i64));
            drop((held, lock, review_lock));
            match result {
                Ok(settled) => {
                    engine.end(
                        "applying local approval",
                        engine.follow(settled).map(|_| ()),
                    );
                    Some(approved.into())
                }
                Err(crate::engine::Refused::Kernel(_)) => refused(),
                Err(_) => None,
            }
        }
        Action::Retry => {
            let spent = path.with_extension("spent");
            let Ok(_reservation) = fs::File::create_new(&spent) else {
                return Some(
                    "Test already reserved. Result unknown. Check before proceeding.".into(),
                );
            };
            drop((held, lock, review_lock));
            let program = Program::new(scratch.as_ref()?.path().join("test"));
            let args = [o.commit.clone().into()];
            let log = path.with_extension("log");
            if OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&log)
                .is_err()
            {
                return Some("Test not started. Could not reserve its log.".into());
            }
            let mut run = Run::new(&program, &args, &log);
            let work = facts::dir(s, g);
            run.dir = Some(&work);
            run.limit = Duration::from_secs(60);
            run.stop = s.stop;
            Some(match run.run() {
                End::Exited(0) => "Test passed. No landing authorized.".into(),
                End::Exited(code) => format!("Test failed (exit {code}). No landing authorized."),
                _ => "Test result unknown. No automatic retry or landing.".into(),
            })
        }
    }
}

fn unchanged_reviews(s: &Settings, o: &Offer) -> bool {
    let all = reviews::of_stop(s, o.at());
    let records: Vec<_> = all.iter().map(|r| json!([r.dir, r.record])).collect();
    !all.iter().any(|r| r.is_open) && json!(records) == o.reviews
}

pub(crate) fn waiting_time(
    s: &Settings,
    at: At<'_>,
    record: &pefleet_kernel::card_times::Record,
) -> Option<Option<i64>> {
    let path = dir(s).join(format!("{}.json", name(at)));
    if !path.is_file() {
        return None;
    }
    let Some(o) = fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Offer>(&b).ok())
    else {
        return Some(None);
    };
    if o.action != Action::Land || o.pending(s) != path || o.result(s).exists() {
        return None;
    }
    Some(o.saved_at.as_ref().and_then(Value::as_i64).filter(|_| {
        record
            .cards
            .iter()
            .any(|c| c.closed_at.is_none() && c.card == o.card)
    }))
}
