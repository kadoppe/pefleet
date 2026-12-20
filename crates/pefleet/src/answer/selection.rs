//! Only the program that wrote a question knows which option asks for a change.
use super::{
    Card, Engine, Places, Scratch, Settings, Status, Value, daemon, facts, fs, json, lock,
};
use crate::drivers::program::{End, Program, Run};
use crate::{extension, files, inbox::selectable as eligible};
use pefleet_kernel::Goal;
use std::collections::BTreeSet;

const READER: &str = "github/comments";
const CHECK: &str = "github/answers";
const HELPER: &str = "github/proposal";
const STALE: &str = "The proposals or their target changed. Read the cards again.";

fn gate(settings: &Settings, card: &Card) -> Result<Goal, String> {
    let queue = settings.store().read()?;
    let goal = queue
        .goal(card.with.as_deref().ok_or(STALE)?)
        .ok_or(STALE)?;
    if !matches!(goal.status(), Status::Gate { .. })
        || !goal.watchers().iter().any(|s| s == READER)
        || !goal
            .watch_gate()
            .and_then(|step| {
                step.get("watch_checks")
                    .as_array()
                    .map(|a| a.iter().any(|c| c == CHECK))
            })
            .unwrap_or(false)
        || !crate::cards::Place::of(settings)?.has(card)
    {
        return Err(STALE.into());
    }
    let kept = daemon::kept(&settings.home);
    if kept.as_ref().is_some_and(|dir| dir != &settings.dir)
        || (kept.is_none() && daemon::running(&settings.home).is_some())
    {
        return Err("Restart inbox after the daemon has started.".into());
    }
    for name in [READER, CHECK, HELPER] {
        if files::find(settings, "extensions", name)
            != Some(settings.dir.join("extensions").join(name))
        {
            return Err("Selecting fixes requires the shipped review extensions.".into());
        }
    }
    Ok(goal.clone())
}

fn target(goal: &Goal) -> Value {
    json!([
        goal.stamp(),
        goal.step_name(),
        goal.get("gate_since"),
        goal.get("branch")
    ])
}

fn query(settings: &Settings, goal: &Goal, cards: &[Card], verify: bool) -> Result<Value, String> {
    let scratch = Scratch::new("choices")?;
    let out = scratch.path().join("out");
    let err = scratch.path().join("err");
    let dir = facts::dir(settings, goal);
    let state = files::goal_state_path(settings, goal.id())?;
    let mut program = Program::new(settings.dir.join("extensions").join(HELPER));
    program.env = extension::environment(settings, goal, state, &dir);
    let input = json!({"version":1,"verify":verify,"cards":cards}).to_string();
    if input.len() > 1024 * 1024 {
        return Err("Too many proposals to compare.".into());
    }
    let end = Run {
        dir: Some(&dir),
        err: &err,
        limit: super::PATIENCE_OF_REVIEW,
        stop: settings.stop,
        input: Some(input.as_bytes()),
        ..Run::new(&program, &["choices".into()], &out)
    }
    .run();
    if !matches!(end, End::Exited(0)) {
        return Err(format!(
            "Cannot verify the proposed fixes. {}",
            extension::message(&extension::read(&err))
        ));
    }
    let mut result: Value =
        serde_json::from_slice(&fs::read(out).map_err(|e| e.to_string())?).map_err(|_| STALE)?;
    if result["version"] != 1 || !result["commit"].is_string() || !result["pr"]["url"].is_string() {
        return Err(STALE.into());
    }
    result["target"] = target(goal);
    let rows = result["rows"].as_array_mut().ok_or(STALE)?;
    let mut names = BTreeSet::new();
    let mut threads = BTreeSet::new();
    for row in rows.iter_mut() {
        let name = row["name"].as_str().ok_or(STALE)?.to_owned();
        let card = cards.iter().find(|c| c.name == name).ok_or(STALE)?;
        if !names.insert(name)
            || !threads.insert(row["thread"]["id"].as_str().ok_or(STALE)?.to_owned())
            || ["change", "reply", "snapshot"]
                .iter()
                .any(|k| row[*k].as_str().is_none_or(|s| s.trim().is_empty()))
            || !(1..=card.text.options.len())
                .contains(&(row["option"].as_u64().ok_or(STALE)? as usize))
        {
            return Err(STALE.into());
        }
        row["card"] = json!(card);
    }
    if !names.contains(&cards[0].name) || (verify && rows.len() != cards.len()) {
        return Err(STALE.into());
    }
    Ok(result)
}

fn queue<'a>(places: &'a Places, card: &Card) -> Result<&'a Settings, String> {
    places
        .queues
        .iter()
        .find(|(home, _)| Some(home) == card.home.as_ref())
        .map(|(_, s)| s.as_ref())
        .ok_or_else(|| STALE.into())
}

pub fn list(places: &Places, entry: &Value) -> Result<Value, String> {
    let anchor: Card = serde_json::from_value(entry["card"].clone()).map_err(|_| STALE)?;
    if !eligible(&anchor)
        || entry["verdict"].is_object()
        || places.cards.look(&anchor)?.as_ref() != Some(&anchor)
    {
        return Err(STALE.into());
    }
    let settings = queue(places, &anchor)?;
    let goal = gate(settings, &anchor)?;
    let mut cards = places.cards.all();
    cards.retain(|c| {
        eligible(c) && c.home == anchor.home && c.with == anchor.with && c.name != anchor.name
    });
    cards.sort_by(|a, b| a.name.cmp(&b.name));
    cards.insert(0, anchor);
    query(settings, &goal, &cards, false)
}

pub fn submit(places: &Places, shown: &Value, via: &str) -> Result<(String, Vec<Value>), String> {
    let rows = shown["rows"].as_array().ok_or(STALE)?;
    let cards = rows
        .iter()
        .map(|r| serde_json::from_value::<Card>(r["card"].clone()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| STALE)?;
    let anchor = cards.first().ok_or(STALE)?;
    if cards
        .iter()
        .any(|c| !eligible(c) || c.home != anchor.home || c.with != anchor.with)
    {
        return Err(STALE.into());
    }
    let settings = queue(places, anchor)?;
    let engine = Engine::new(settings.clone());
    let goal = gate(settings, anchor)?;
    if query(settings, &goal, &cards, true)? != *shown {
        return Err(STALE.into());
    }
    let _queue = engine.lock()?;
    if target(&gate(settings, anchor)?) != shown["target"] {
        return Err(STALE.into());
    }
    let locked = lock(&places.cards)?;
    let mut pending = vec![];
    for (row, mut card) in rows.iter().zip(cards) {
        if locked.same(&card).as_ref() != Some(&card) {
            return Err(STALE.into());
        }
        let mut answer = super::make_answer(
            &card,
            super::Say::Option(row["option"].as_u64().ok_or(STALE)? as usize),
            via,
        )?;
        answer
            .rest
            .insert("selection_v1".into(), row["snapshot"].clone());
        card.answers.push(answer);
        pending.push(card);
    }
    let mut report = vec![];
    let mut stopped = false;
    let mut given = Vec::new();
    for (row, card) in rows.iter().zip(pending) {
        let outcome = if stopped {
            "unattempted".into()
        } else if settings
            .stop
            .is_some_and(|stop| stop.load(std::sync::atomic::Ordering::Relaxed))
        {
            stopped = true;
            "unattempted (interrupted)".into()
        } else {
            match locked.write(&card) {
                Ok(()) => {
                    given.push(super::given(&card.answers[0]));
                    format!("recorded at {}", card.answers[0].at)
                }
                Err(e) => {
                    stopped = true;
                    match places.cards.look(&card) {
                        Ok(Some(actual)) if actual == card => {
                            given.push(super::given(&card.answers[0]));
                            format!("recorded despite error: {e}")
                        }
                        Ok(Some(actual)) if actual.answers.is_empty() => format!("failed: {e}"),
                        _ => format!("unknown result, check the card: {e}"),
                    }
                }
            }
        };
        report.push(format!(
            "{} · {} · {outcome}",
            card.name, row["thread"]["id"]
        ));
    }
    Ok((
        format!("{} recorded\n{}", given.len(), report.join("\n")),
        given,
    ))
}
