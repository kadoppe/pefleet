//! Reserve one operator response without writing an inbox answer or a verdict.
use super::{
    Cards, Done, Engine, Fit, Kind, Place, Value, fit, id, json, need_queue, read_text, say, told,
    worker,
};
use crate::monitor::wake::{self, digest};
use pefleet_kernel::cards::reconcile::{Decision, Record, State, decide};
use serde::Deserialize;
use std::collections::BTreeMap;

const KEY: &str = "operator_reconciliation";
const STALE: &str = "Recheck the original conversation, card, answers and scope before acting";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    scope: String,
    snapshot: Option<String>,
    message: Option<String>,
    choice: Option<Value>,
    corrects: Option<String>,
    complete: Option<String>,
}

fn response(state: &str, snapshot: &str, record: Option<&Record>, reserved: bool) -> String {
    json!({"state":state,"snapshot":snapshot,
        "reservation":record.filter(|_|reserved).map(|r|&r.token),
        "conflict":record.filter(|r|r.state==State::Held).map(|r|&r.token)
    })
    .to_string()
}

pub(super) fn run(e: &Engine, args: &[&str]) -> Done {
    let (name, goal, file) = match args {
        [name, file] => (*name, false, *file),
        ["--goal", name, file] => (*name, true, *file),
        _ => return told("Use card --reconcile [--goal] NAME FILE"),
    };
    need_queue(e)?;
    let request: Request = serde_json::from_str(&read_text(&e.settings, file, "reconciliation")?)
        .map_err(|_| "Invalid reconciliation request".to_string())?;
    if request.scope.trim().is_empty()
        || worker(e).is_some()
        || request.message.is_some() != request.choice.is_some()
        || request
            .message
            .as_ref()
            .is_some_and(|m| m.trim().is_empty())
        || request.choice.as_ref().is_some_and(|v| {
            !matches!(v, Value::Bool(_))
                && !v.as_u64().is_some_and(|n| n > 0)
                && v.as_str().is_none_or(|s| s.trim().is_empty())
        })
        || request.complete.is_some() && (request.message.is_some() || request.corrects.is_some())
        || request.snapshot.is_none()
            && (request.message.is_some()
                || request.complete.is_some()
                || request.corrects.is_some())
    {
        return told(STALE);
    }
    let cards = Cards::of(e.settings.given.as_ref())?;
    let place = Place::of(&e.settings)?;
    let found = place.find(&cards, name, goal)?;
    let before = e.store.read()?;
    if !place.has(&found)
        || found.to.is_some()
        || found.text.wait_only == Some(true)
        || found.rest.keys().any(|key| key.starts_with("planned_"))
        || fit(e, &place, &found)? != Some(Fit::Now)
    {
        return told(STALE);
    }
    let queue_lock = e.lock()?;
    let owner = wake::recovery::recipient(e)?;
    let queue = e.store.read()?;
    queue.check_usable().map_err(|err| err.to_string())?;
    let work = found
        .about()
        .and_then(|name| queue.goal(name))
        .map(|g| g.json());
    if let Some(name) = found.about()
        && (work.is_none() || before.goal(name).map(|g| g.json()) != work)
    {
        return told(STALE);
    }
    let locked = cards.lock(|| true)?;
    let mut card = locked
        .same(&found)
        .filter(|card| card == &found)
        .ok_or_else(|| STALE.to_string())?;
    let revision = id(&card);
    if card
        .answers
        .last()
        .is_some_and(|a| a.taken_at.is_none() || a.taken_by.is_none() || a.taken_by != e.asker())
    {
        return told("Take the current reply in the original chat first. Check any prior reader.");
    }
    let scope = digest(json!([revision, request.scope]).to_string());
    let replies: Vec<_> = card
        .answers
        .iter()
        .map(|a| {
            digest(
                json!([
                    a.at,
                    a.taken_at,
                    a.taken_by,
                    a.via,
                    a.answer,
                    a.text,
                    a.option,
                    a.rest.get("reply_id")
                ])
                .to_string(),
            )
        })
        .collect();
    let snapshot = digest(json!([owner, scope, replies, work]).to_string());
    let mut ledger: BTreeMap<String, Record> = card
        .rest
        .get(KEY)
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|_| STALE.to_string())?
        .unwrap_or_default();
    let prior = ledger.get(&scope);
    let Some(token) = request.snapshot else {
        let result = response(
            match prior.map(|r| &r.state) {
                None => "pending",
                Some(State::Held) => "held",
                Some(State::Reserved) => "check",
                Some(State::Applied) => "applied",
            },
            &snapshot,
            prior,
            false,
        );
        drop((locked, queue_lock));
        say(&result);
        return Ok(());
    };
    if token != snapshot {
        return told(STALE);
    }
    if let Some(reservation) = request.complete {
        let record = ledger
            .get_mut(&scope)
            .filter(|r| {
                r.state == State::Reserved
                    && r.token == reservation
                    && r.replies == replies
                    && r.snapshot == snapshot
            })
            .ok_or_else(|| STALE.to_string())?;
        record.state = State::Applied;
        card.rest.insert(KEY.into(), json!(ledger));
        locked.write(&card)?;
        drop((locked, queue_lock));
        say(&response("applied", &snapshot, None, false));
        return Ok(());
    }
    let inbox = if let Some(a) = card.answers.last() {
        let value = match a.answer {
            Kind::Yes => json!(true),
            Kind::No => json!(false),
            Kind::Text => json!(a.text),
            Kind::Option => json!(a.option.ok_or_else(|| STALE.to_string())?),
            Kind::Other(_) => return told(STALE),
        };
        Some(digest(value.to_string()))
    } else {
        None
    };
    let chat = request.choice.map(|v| digest(v.to_string()));
    let message = request.message.map(digest);
    // A changed scope cannot make the same submitted decision spendable again.
    if ledger.iter().any(|(key, record)| {
        key != &scope
            && (message
                .as_ref()
                .is_some_and(|m| record.messages.contains(m))
                || replies
                    .last()
                    .is_some_and(|r| record.replies.last() == Some(r)))
    }) {
        return told("This answer belongs to another scope. Clarify the intended action.");
    }
    let mut messages = prior.map(|r| r.messages.clone()).unwrap_or_default();
    if request.corrects.is_some()
        && prior.is_none_or(|r| r.state == State::Held)
        && message.as_ref().is_none_or(|m| messages.contains(m))
    {
        return told(STALE);
    }
    if let Some(m) = message
        && !messages.contains(&m)
    {
        messages.push(m);
    }
    let decision = decide(
        prior,
        inbox.as_deref(),
        chat.as_deref(),
        request.corrects.as_deref(),
        &replies,
    );
    let state = match decision {
        Decision::Check | Decision::Applied => {
            drop((locked, queue_lock));
            say(&response(
                if matches!(decision, Decision::Applied) {
                    "applied"
                } else {
                    "check"
                },
                &snapshot,
                None,
                false,
            ));
            return Ok(());
        }
        Decision::Hold => State::Held,
        Decision::Reserve => State::Reserved,
    };
    let reserved = state == State::Reserved;
    let record = Record {
        snapshot: snapshot.clone(),
        state,
        choice: chat.or(inbox).ok_or_else(|| STALE.to_string())?,
        replies,
        messages,
        token: wake::id()?,
    };
    ledger.insert(scope.clone(), record);
    card.rest.insert(KEY.into(), json!(ledger));
    locked.write(&card)?;
    drop((locked, queue_lock));
    say(&response(
        if reserved { "reserved" } else { "held" },
        &snapshot,
        ledger.get(&scope),
        reserved,
    ));
    Ok(())
}
