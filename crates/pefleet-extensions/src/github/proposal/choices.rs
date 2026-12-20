//! Read-only comparison of the changes offered on open questions.
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io::Read;

use super::super::{answers, comments, open_comments};
use super::PROGRAM;
use crate::answer::{Answer, End};
use crate::git::{Git, local};
use crate::{jq, state, world::World};
use serde_json::{Value, json};

fn stale() -> End {
    End::Broken("The selected proposal or its revision changed. Read the cards again.".into())
}

/// Leave out bookkeeping that changes as the answer is carried out.
fn snapshot(file: &Value) -> Result<Value, End> {
    let fields = jq::pick(
        file,
        &[
            "name", "goal", "key", "at", "pr", "thread", "version", "commit", "heads", "people",
            "kind", "proposal", "actions", "card",
        ],
    )
    .ok_or_else(stale)?;
    let bytes = crate::json::as_jq_writes(&jq::sorted(&fields));
    Ok(json!(Git::plain().hash(&bytes)?))
}

pub fn check(file: &Value, answer: &Value) -> Result<(), End> {
    if let Some(expected) = answer.get("selection_v1")
        && (answer["answer"] != "option"
            || answer
                .get("action")
                .is_some_and(|action| action != "change")
            || answers::change_option(file).map(Value::from).as_ref() != Some(&answer["option"])
            || snapshot(file)? != *expected)
    {
        return Err(stale());
    }
    Ok(())
}

pub fn current(file: &Value, pr: &Value) -> bool {
    pr["state"] == "OPEN"
        && file["pr"]["id"] == pr["id"]
        && file["pr"]["number"] == pr["number"]
        && file["pr"]["url"] == pr["url"]
        && file["commit"] == pr["head"]
        && pr["threads"].as_array().is_some_and(|threads| {
            threads.iter().any(|t| {
                t["id"] == file["thread"]["id"]
                    && t["open"] == true
                    && t["version"] == file["version"]
            })
        })
}

pub fn local_matches(file: &Value, branch: &str) -> Result<bool, End> {
    Ok(file["heads"][branch] == file["commit"]
        && Git::plain()
            .commit(&local(OsStr::new(branch)))?
            .is_some_and(|head| file["commit"] == head))
}

fn candidate(world: &World, card: &Value, goal: &str) -> Option<Value> {
    let name = card["name"].as_str()?;
    if name.is_empty()
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || card["to"] != PROGRAM
        || card["with"] != goal
    {
        return None;
    }
    let file = state::document(&state::proposals(world).ok()?.join(format!("{name}.json")))?;
    let commit = file["commit"].as_str()?;
    if file["name"] != name
        || file["goal"] != goal
        || file["asked"] != true
        || file["kind"] != "proposal"
        || !matches!(commit.len(), 40 | 64)
        || !commit.bytes().all(|b| b.is_ascii_hexdigit())
        || !file["pr"]["id"].is_string()
        || !file["pr"]["number"].is_number()
        || !file["pr"]["url"].is_string()
        || !file["thread"]["id"].is_string()
        || !file["version"].is_array()
        || ["decided", "done", "made", "carried"]
            .iter()
            .any(|k| !file[*k].is_null())
        || !super::same_text(&file["card"], card)
    {
        return None;
    }
    answers::change_option(&file)?;
    Some(file)
}

pub fn run(world: &World) -> Result<Answer, End> {
    let request: Value =
        serde_json::from_reader(std::io::stdin().take(1024 * 1024)).map_err(|_| stale())?;
    let goal = world
        .goal()
        .ok_or_else(stale)?
        .into_string()
        .map_err(|_| stale())?;
    let history = state::document(
        &state::proposals(world)?
            .join("goals")
            .join(format!("{goal}.json")),
    )
    .ok_or_else(stale)?;
    if history["base"] != world.started_at()? {
        return Err(stale());
    }
    let cards = request["cards"].as_array().ok_or_else(stale)?;
    let verify = request["verify"].as_bool().ok_or_else(stale)?;
    if request["version"] != 1 {
        return Err(stale());
    }
    let anchor = candidate(world, cards.first().ok_or_else(stale)?, &goal).ok_or_else(stale)?;
    let mut prs = state::document(&world.state()?.join("prs.json"))
        .filter(comments::is_list_of_prs)
        .ok_or_else(stale)?;
    state::only_named(world, &mut prs);
    let mut mapped = prs
        .as_array()
        .ok_or_else(stale)?
        .iter()
        .filter(|p| p["url"] == anchor["pr"]["url"] && p["state"] != "MERGED");
    let pr = mapped.next().ok_or_else(stale)?;
    let branch = pr["branch"].as_str().ok_or_else(stale)?;
    if mapped.next().is_some() {
        return Err(stale());
    }
    let live = if verify {
        let live = open_comments::read(
            &open_comments::world(),
            pr["url"].as_str().ok_or_else(stale)?,
        )?;
        if !local_matches(&anchor, branch)? {
            return Err(stale());
        }
        Some(live)
    } else {
        None
    };
    let mut rows = vec![];
    let mut threads = BTreeSet::new();
    for card in cards {
        let Some(file) = candidate(world, card, &goal).filter(|f| {
            f["pr"] == anchor["pr"]
                && f["commit"] == anchor["commit"]
                && f["heads"][branch] == anchor["commit"]
        }) else {
            if verify {
                return Err(stale());
            }
            continue;
        };
        if !threads.insert(file["thread"]["id"].as_str().ok_or_else(stale)?.to_owned())
            || live.as_ref().is_some_and(|pr| !current(&file, pr))
        {
            return Err(stale());
        }
        let people: Vec<_> = file["people"]
            .as_array()
            .ok_or_else(stale)?
            .iter()
            .filter_map(|p| p["login"].as_str())
            .collect();
        rows.push(json!({
            "name":file["name"], "thread":file["thread"], "change":file["proposal"]["change"],
            "reply":file["proposal"]["replies"]["change"], "option":answers::change_option(&file),
            "people":people.join(", "), "why":file["proposal"]["why"], "snapshot":snapshot(&file)?
        }));
    }
    Ok(Answer::Says(
        json!({"version":1,"pr":anchor["pr"],"commit":anchor["commit"],"rows":rows})
            .to_string()
            .into_bytes(),
    ))
}
