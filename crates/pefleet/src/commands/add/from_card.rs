//! Private pre-admission questions. The extension owns the source, the command owns
//! the exact issue and the last answer, and only Event::Add can take the item.
use super::*;
use crate::{
    cards,
    engine::{now, say},
    tracker,
};
use pefleet_kernel::{
    cards::{Card, Kind, Text, is_name},
    issues::admit,
};
use sha2::{Digest, Sha256};
use std::io::{self, BufRead, Read, Write};
use std::os::unix::fs::MetadataExt;

fn digest(data: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn preview(e: &Engine, input: &Value) -> Result<(Value, Option<NewGoal>), Failure> {
    let s = &e.settings;
    let draft = || Ok((json!({"route":"draft"}), None));
    let Some(url) = input["url"].as_str() else {
        return draft();
    };
    if s.tracker.is_empty() || s.tracker_people.is_empty() {
        return draft();
    }
    let queue = e.store.read()?;
    let taken = queue.taken()?;
    let items: Vec<_> = taken.iter().map(|t| t.item).collect();
    // Search by configured selection, never by words or URLs supplied by the source.
    let (list, extra) = tracker::look(s, &items, &s.tracker_people)?;
    let mut matches = list.issues.iter().chain(&extra).filter(|i| i.url == url);
    let Some(row) = matches.next() else {
        return draft();
    };
    if matches.any(|i| i.item != row.item) {
        return draft();
    }
    if let Some(t) = taken.iter().find(|t| t.item == row.item) {
        return Ok((
            json!({"route":"tracked","by":t.goals.first().map(|g|g.goal)}),
            None,
        ));
    }
    admit(row, &s.tracker_people)?;
    let issue = tracker::find(s, &row.url)?;
    if issue.item != row.item || issue.url != row.url {
        return draft();
    }
    admit(&issue, &s.tracker_people)?;
    let id = format!("issue-{}", &digest(&issue.item)[..16]);
    need_fit(s, None, "add --from-card", "Not added.")?;
    if issues::remark(s, &issue, &id)?.is_some() {
        return draft();
    }
    let mut new = new_goal(s, &[&id, "Issue", "--ask-person"])?;
    new.goal.insert(
        "prompt".into(),
        json!(planned::brief(&issue, &id).map_err(String::from)?),
    );
    new.goal
        .insert("from".into(), json!({"item":issue.item,"url":issue.url}));
    let mut stable = new.goal.clone();
    stable.shift_remove("wait_id");
    let stamp = digest(format!(
        "{issue:?}{:?}",
        json!([stable, s.tracker, s.tracker_people, s.issue_check])
    ));
    Ok((
        json!({"route":"add","id":id,"title":issue.title,"stamp":stamp}),
        Some(new),
    ))
}

fn revision(q: &Card) -> String {
    let mut bare = q.clone();
    bare.answers.clear();
    bare.report = None;
    bare.rest.remove("intake_result");
    digest(json!(bare).to_string())
}

fn current(e: &Engine, input: &Value) -> Done {
    let m = std::fs::metadata(&e.settings.home).map_err(|_| "queue missing".to_string())?;
    if input["home"] != json!([m.dev(), m.ino()]) {
        return told("different queue");
    }
    Ok(())
}

pub(super) fn run(e: &Engine, name: &str) -> Done {
    if !is_name(name) || e.is_of_agent() {
        return told("private intake needs a named program question");
    }
    let mut lines = io::stdin().lock().take(65536).lines();
    let first = lines
        .next()
        .and_then(Result::ok)
        .ok_or("missing intake request".to_string())?;
    let input: Value =
        serde_json::from_str(&first).map_err(|_| "invalid intake request".to_string())?;
    current(e, &input)?;
    let op = input["op"].as_str().unwrap_or_default();
    if op == "preview" {
        let (p, _) = preview(e, &input)?;
        say(&p.to_string());
        return Ok(());
    }
    let c = cards::Cards::of(e.settings.given.as_ref())?;
    let mut key = cards::Place::of(&e.settings)?.card(name, false, now());
    let reader = "mentions-listener";
    let lookup = || -> Result<Card, Failure> {
        let q = c.look(&key)?.ok_or("missing question".to_string())?;
        if q.to.as_deref() != Some(reader)
            || q.rest.get("private_intake") != Some(&Value::Bool(true))
            || (input["revision"] != revision(&q)
                && !(matches!(op, "retire" | "dismiss")
                    && input["revision"] == ""
                    && input["evidence"].is_string()
                    && q.rest.get("source_revision") == Some(&input["evidence"])))
        {
            return told("question changed");
        }
        Ok(q)
    };
    if op == "offer" || op == "covered" {
        let lock = c.lock(|| e.is_over())?;
        let text = Text::read(&input["card"], false)?;
        if !text.options.is_empty() {
            return told("expected yes or no");
        }
        if let Some(q) = c.look(&key)? {
            if q.text != text
                || q.to.as_deref() != Some(reader)
                || q.rest.get("basis") != Some(&input["basis"])
                || q.rest.get("source_revision") != Some(&input["evidence"])
            {
                return told("occupied question name");
            }
            key = q;
        } else {
            if c.last_closed(&key)?.is_some() {
                if op == "covered" {
                    return Ok(());
                }
                return told("question already closed");
            }
            key.from = e.settings.project_name().into();
            key.text = text;
            key.to = Some(reader.into());
            key.rest.insert("private_intake".into(), json!(true));
            key.rest.insert("basis".into(), input["basis"].clone());
            key.rest
                .insert("source_revision".into(), input["evidence"].clone());
            if op == "covered" {
                let report = input["report"]
                    .as_str()
                    .filter(|v| v.len() < 512 && !v.contains(char::is_control))
                    .ok_or("invalid report".to_string())?;
                lock.close(&key, Some(report), now())?;
                return Ok(());
            }
            lock.write(&key)?;
        }
        say(&json!({"revision":revision(&key)}).to_string());
        return Ok(());
    }
    if op == "receipt" {
        let q = c.last_closed(&key)?.ok_or("missing receipt".to_string())?;
        if revision(&q) != input["revision"]
            && !(input["revision"] == ""
                && input["evidence"].is_string()
                && q.rest.get("source_revision") == Some(&input["evidence"])
                && q.rest.get("intake_result") == Some(&json!("dismiss")))
        {
            return told("different receipt");
        }
        say(&json!({"result":q.rest.get("intake_result")}).to_string());
        return Ok(());
    }
    let report = input["report"]
        .as_str()
        .filter(|r| !r.is_empty() && r.len() < 1024 && !r.contains(char::is_control))
        .ok_or("missing report".to_string())?;
    let check = |q: &Card, kind: Kind| -> Done {
        let [a] = q.answers.as_slice() else {
            return told("expected one answer");
        };
        if a.answer != kind
            || a.taken_at.is_none()
            || a.option.is_some()
            || (kind != Kind::No && q.rest.get("basis") != Some(&input["basis"]))
        {
            return told("answer changed");
        }
        Ok(())
    };
    if op == "add" {
        let question = lookup()?;
        check(&question, Kind::Yes)?;
        let (p, new) = preview(e, &input)?;
        let Some(new) = new else {
            return told("issue unavailable");
        };
        if p != input["basis"] {
            return told("issue changed");
        }
        let id = text(&p["id"]);
        // A tracker can take seconds. Ask for fresh source evidence after it answers,
        // before taking either lock. EOF (including a lost caller) never approves.
        let started = now();
        say("ready");
        io::stdout()
            .flush()
            .map_err(|_| "caller left".to_string())?;
        if lines.next().and_then(Result::ok).as_deref() != Some("proceed") {
            return told("confirmation missing");
        }
        let mut guard = None;
        let added = settle_add(e, &id, new.goal, new.place, new.again, |_, _| {
            let lock = c.lock(|| true)?;
            current(e, &input)?;
            // Intake cannot supply a per-goal policy reason. A policy may
            // have appeared while waiting for the source or the queue.
            if e.settings
                .home
                .join(crate::policy::POLICY)
                .try_exists()
                .unwrap_or(true)
            {
                return told("check the queue policy before adding");
            }
            if lookup()? != question || !(0..=45).contains(&(now() - started)) {
                return told("approval expired or changed");
            }
            guard = Some(lock);
            Ok(())
        })?;
        if let Some(lock) = guard {
            let mut question = question;
            question.rest.insert("intake_result".into(), json!("add"));
            lock.close(&question, Some(report), now())?;
        }
        return finish(e, e.follow(added)).map(drop);
    }
    let lock = c.lock(|| e.is_over())?;
    let mut q = lookup()?;
    match op {
        "dismiss" => check(&q, Kind::No)?,
        "draft" if input["basis"]["route"] == "draft" => check(&q, Kind::Yes)?,
        // A No may arrive while a slow preview invalidates the offer.
        // Leave it for the normal dismissal pass instead of losing it.
        "retire" if matches!(q.answers.as_slice(),[a] if a.answer==Kind::No) => {
            return told("dismissal pending");
        }
        "retire" => {}
        _ => return told("unknown intake action"),
    }
    q.rest.insert("intake_result".into(), json!(op));
    lock.close(&q, Some(report), now())?;
    Ok(())
}
