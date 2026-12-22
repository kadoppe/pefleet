//! A single local page made only from the public object of `state`.
//! Never include the object itself. Even a reason or a command can quote private text.

use serde_json::Value;

use crate::engine::local_time;

// All names go into text nodes, never into markup, CSS or attributes.
fn name(value: &Value) -> String {
    value
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("Unknown")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn elapsed(goal: &Value, now: i64) -> String {
    let Some(seconds) = goal["since"]
        .as_i64()
        .filter(|&t| (0..=now).contains(&t))
        .map(|t| now - t)
    else {
        return "Unknown".into();
    };
    format!(
        "{}h {:02}m {:02}s",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

fn progress(goal: &Value) -> String {
    let steps = goal["steps"].as_array().map_or(&[][..], Vec::as_slice);
    let step = &goal["step"];
    match steps
        .iter()
        .position(|s| step.is_string() && s["name"] == *step)
    {
        Some(i) => format!("{} · {} of {}", name(step), i + 1, steps.len()),
        None => "Unknown".into(),
    }
}

fn dependency(wait: &Value) -> String {
    let reason = match wait["kind"].as_str() {
        Some("after") => "After".into(),
        Some("resource") => format!("Resource {} held by", name(&wait["resource"])),
        Some("turn") => "Turn after".into(),
        Some("slot") => return "Free slot".into(),
        Some("check") => return "Check to finish".into(),
        Some("disk") => return "Disk space".into(),
        Some("usage_limit") => return "Usage limit".into(),
        _ => return "Unknown dependency".into(),
    };
    let goals = wait["goals"].as_array().map_or(&[][..], Vec::as_slice);
    let mut text = format!(
        "{reason} {}",
        goals.iter().map(name).collect::<Vec<_>>().join(", ")
    );
    if !wait["step"].is_null() {
        text.push_str(&format!(" at {}", name(&wait["step"])));
    }
    text
}

fn reasons(goal: &Value, quiet_from: Option<i64>) -> String {
    let mut reasons = Vec::new();
    let need = &goal["needs_person"];
    if !goal["waits_elsewhere"].is_null() {
        reasons.push(format!("Waiting for {}", name(&goal["waits_elsewhere"])));
    } else if !need.is_null() {
        reasons.push(
            match need["why"].as_str() {
                Some("gate") if need["paused_since"].is_number() => "Gate paused",
                Some("gate") => "Gate decision",
                Some("park") => "Parked for a decision",
                Some("ready") => "Ready to accept",
                Some("watch") => "Watcher needs attention",
                Some("dialog") => "Answer in terminal",
                Some("check") => "Check has not ended",
                _ => "Unknown reason",
            }
            .into(),
        );
    }
    if !goal["busy_with"].is_null() {
        reasons.push(name(&goal["busy_with"]));
    }
    if !goal["usage_limit"].is_null() {
        reasons.push("Usage limit".into());
    }
    if let Some(waits) = goal["waits_for"].as_array() {
        reasons.extend(waits.iter().map(dependency));
    }
    if goal["status"] == "running" {
        match goal["quiet"].as_i64() {
            None => reasons.push("Worker activity unknown".into()),
            Some(t) if quiet_from.is_some_and(|limit| t >= limit) => {
                reasons.push(format!("Quiet for {t}s"))
            }
            _ => {}
        }
    }
    if reasons.is_empty() {
        return "—".into();
    }
    reasons.join("<br>")
}

fn group(goal: &Value) -> usize {
    if !goal["needs_person"].is_null() && goal["waits_elsewhere"].is_null() {
        return 0;
    }
    match goal["status"].as_str() {
        Some("running" | "launching") => 1,
        Some("done") => 3,
        _ => 2,
    }
}

pub(super) fn page(state: &Value) -> String {
    let mut html = String::from(include_str!("dashboard.html"));
    let now = state["as_of"].as_i64().expect("state has a time");
    html.push_str(&format!("<h1>{}</h1><p>Snapshot · {} local time · May be stale. Run <code>pefleet state --html</code> again to refresh.</p>", name(&state["queue"]["name"]), local_time(now)));
    if state["daemon"].is_null() {
        html.push_str("<p><strong>No daemon running.</strong> Goals may have stopped moving.</p>");
    }
    if !state["queue"]["problem"].is_null() {
        html.push_str("<p><strong>Queue unavailable or damaged.</strong> Check the queue before relying on this view.</p>");
        // A field meant to be a name may contain a whole object in a damaged queue.
        html.push_str("</main>\n");
        return html;
    }
    let goals = state["goals"].as_array().expect("state has goals");
    if goals.is_empty() {
        html.push_str("<p>No goals in this queue.</p>");
    }
    for (i, title) in ["Needs you", "Running", "Waiting and pending", "Done"]
        .iter()
        .enumerate()
    {
        let rows: Vec<_> = goals.iter().filter(|g| group(g) == i).collect();
        if rows.is_empty() {
            continue;
        }
        html.push_str(&format!("<section><h2>{title} · {}</h2><div><table><thead><tr><th>Goal</th><th>Status</th><th>Step</th><th>Elapsed in state</th><th>Reason or dependency</th></tr></thead><tbody>", rows.len()));
        for goal in rows {
            html.push_str(&format!(
                "<tr><th scope=row>{}</th><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                name(&goal["goal"]),
                name(&goal["status"]),
                progress(goal),
                elapsed(goal, now),
                reasons(goal, state["quiet_from"].as_i64())
            ));
        }
        html.push_str("</tbody></table></div></section>");
    }
    html.push_str("</main>\n");
    html
}
