//! A separate queue operation. The only mutation sets one single-select value by ID.
use crate::{
    answer::{Answer, End},
    tracker::{Tracker, planned},
    world::World,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    selection: Value,
    host: String,
    repo: String,
    viewer: String,
    building: String,
    review: String,
    done: String,
    cursor: Value,
    entry: Option<String>,
    change: Option<Change>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    expected: String,
    target: String,
}

pub fn run(world: &World) -> Result<Answer, End> {
    let bad = || End::Broken("invalid project status request".into());
    let q: Request = serde_json::from_slice(&world.input()?).map_err(|_| bad())?;
    let t = Tracker::of(world)?;
    let b = &q.selection;
    let options = [q.building.as_str(), &q.review, &q.done];
    let planned = b["option"].as_str().ok_or_else(bad)?;
    let ids = [planned, options[0], options[1], options[2]];
    if world.goal().is_some()
        || !t.matches(&q.host, &q.repo)
        || q.viewer.is_empty()
        || ids
            .iter()
            .enumerate()
            .any(|(i, id)| id.is_empty() || ids[..i].contains(id))
    {
        return Err(bad());
    }
    let args = world.args();
    let result = match (args.first().and_then(|v| v.to_str()), q.change) {
        (Some("inventory"), None) => {
            planned::inventory(&t, b, &q.viewer, &options, &q.cursor, q.entry.as_deref())?
        }
        (Some("assign"), Some(change)) => {
            let entry = q.entry.filter(|s| !s.is_empty()).ok_or_else(bad)?;
            if !options.contains(&change.target.as_str())
                || !ids.contains(&change.expected.as_str())
                || change.target == change.expected
            {
                return Err(bad());
            }
            let grant = json!({
                "version":1,"enabled":true,"writer":"github/project-status",
                "selection":b,"host":q.host,"repo":q.repo,"viewer":q.viewer,
                "building":q.building,"review":q.review,"done":q.done
            });
            if !crate::state::project_assignment(
                world,
                &grant,
                &entry,
                &change.expected,
                &change.target,
            ) {
                return Err(bad());
            }
            let input = json!({"projectId":b["project"],"itemId":entry,"fieldId":b["field"],"value":{"singleSelectOptionId":change.target}});
            let reply=t.document("mutation($input:UpdateProjectV2ItemFieldValueInput!){updateProjectV2ItemFieldValue(input:$input){projectV2Item{id}}}",json!({"input":input}),false)?;
            if reply["updateProjectV2ItemFieldValue"]["projectV2Item"]["id"] != entry {
                return Err(bad());
            }
            json!({"entry":entry})
        }
        _ => return Err(bad()),
    };
    Ok(Answer::Says(result.to_string().into_bytes()))
}
