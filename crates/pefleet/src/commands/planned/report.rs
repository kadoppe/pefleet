//! A replaceable observation, never a reservation. Only the queue decides whether to add.
use super::*;
use crate::shown::visible;
use pefleet_kernel::cards::Text;

const REPORT: &str = "planned-report.json";
const SOURCE: &str = "pefleet Planned intake";

/// Only first-admission previews have this evidence. Live reports record actual outcomes.
pub(super) fn eligibility(state: &Value, checked: Vec<&str>, configured: bool) -> Value {
    if state != "eligible" {
        let status = if state == "blocked" {
            "blocked"
        } else {
            "not_candidate"
        };
        return json!({"status":status, "checked":checked, "issue_check":"not_reached",
            "deferred":[], "may_block":[]});
    }
    let mut deferred = Vec::new();
    let mut blockers = Vec::new();
    if configured {
        deferred.push("issue_check");
        blockers.extend(["veto", "check_unavailable"]);
    }
    deferred.extend(["fresh_issue", "local_recheck", "queue_add"]);
    blockers.extend(["issue_changed_or_unverified", "local_change", "add_refused"]);
    let check = if configured { "deferred" } else { "off" };
    json!({"status":"provisional", "checked":checked, "issue_check":check,
        "deferred":deferred, "may_block":blockers})
}

fn explanation(evidence: &Value) -> String {
    let groups = items(&evidence["checked"])
        .iter()
        .map(|group| match group.as_str() {
            Some("current_issue") => "current open issue",
            Some("goal") => "proposed goal",
            Some(name) => name,
            None => "",
        })
        .collect::<Vec<_>>();
    if groups.is_empty() {
        return "No candidate checks passed.".into();
    }
    let checked = format!("Checked {}.", groups.join(", "));
    let check = match evidence["issue_check"].as_str() {
        Some("deferred") => {
            "Project issue check deferred. Advice allows admission. A veto or unavailable answer blocks it."
        }
        Some("off") => "Project issue check off.",
        _ => return checked,
    };
    format!(
        "{checked} {check} Fresh issue and trust checks, local settings and name checks, and the final queue add can still fail."
    )
}

pub(super) fn show(scan: &Scan, json: bool) {
    if json {
        say(&scan.header.to_string());
        for row in &scan.rows {
            say(&row.to_string());
        }
        say(&json!({"type":"end","complete":scan.complete,"problem":scan.problem,"count":scan.rows.len()}).to_string());
    } else {
        say(&format!(
            "Planned preview (subject to fresh checks) {}",
            scan.header
        ));
        if scan.header["enabled"] == false {
            say("Planned intake is disabled in this binding.");
        }
        say(
            "These results use preview settings. A running daemon may use different settings and act independently.",
        );
        say(
            "Preview starts nothing and does not assess verification criteria. Added goals may wait for capacity or resources.",
        );
        for row in &scan.rows {
            let evidence = &row["eligibility"];
            let state = if evidence["status"] == "provisional" {
                "eligible (provisional)"
            } else {
                row["state"].as_str().unwrap_or_default()
            };
            let mut fields = ["entry", "item", "url", "kind"]
                .map(|key| text(&row[key]))
                .to_vec();
            fields.push(state.to_owned());
            for key in ["by", "reason", "goal"] {
                if key == "goal" && row["by"].is_string() {
                    continue;
                }
                if let Some(value) = row[key].as_str().filter(|v| !v.is_empty()) {
                    fields.push(value.to_owned());
                }
            }
            if let Some(follow) = row.get("follow_up") {
                fields.push(follow.to_string());
            }
            let line = format!("{}  {}", fields.join(" "), explanation(evidence));
            say(&visible(line.as_bytes()));
        }
        say(&format!(
            "{} entries, complete = {}",
            scan.rows.len(),
            scan.complete
        ));
    }
}

pub(super) fn save(engine: &Engine, name: &str, report: &Value) -> std::io::Result<()> {
    let home = &engine.settings.home;
    let tmp = home.join(format!(".planned-{}-{}", std::process::id(), now()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = (|| {
        serde_json::to_writer(&mut file, report)?;
        file.flush()?;
        if name != REPORT {
            file.sync_all()?;
        }
        if engine.is_over() {
            return Err(std::io::Error::other("stopped"));
        }
        fs::rename(&tmp, home.join(name))
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub(super) fn publish(engine: &Engine, scan: &Scan) {
    let s = &engine.settings;
    let old: Value = private(s, REPORT)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let blocked: Vec<_> = scan
        .rows
        .iter()
        .filter(|r| r["state"] == "blocked" || r["follow_up"]["status"] == "blocked")
        .collect();
    let mut problems = BTreeSet::new();
    if let Some(problem) = scan.problem {
        problems.insert(problem);
    }
    for row in &blocked {
        if let Some(why) = row["reason"].as_str() {
            problems.insert(why);
        }
    }
    let mut report = json!({"at":now(),"complete":scan.complete,"header":scan.header,"problem":scan.problem,"rows":scan.rows,"blocked":blocked.len()});
    if !scan.complete {
        report["last_complete"] = if old["complete"] == true {
            old.clone()
        } else {
            old["last_complete"].clone()
        };
    }
    if old["rows"] != report["rows"] || old["problem"] != report["problem"] {
        engine.log(&format!(
            "Planned: {} entries, {} blocked, {}",
            scan.rows.len(),
            blocked.len(),
            scan.problem.unwrap_or("scan complete")
        ));
    }
    let same = old["problem"] == report["problem"]
        && old["header"]["binding"] == report["header"]["binding"]
        && old["rows"].as_array().is_some_and(|rows| {
            rows.iter()
                .filter(|r| r["state"] == "blocked" || r["follow_up"]["status"] == "blocked")
                .eq(blocked.iter().copied())
        });
    if save(engine, REPORT, &report).is_err() {
        engine.log("WARN cannot write planned-report.json");
        problems.insert("check planned-report.json permissions");
    }
    if !engine.is_over() && card(engine, problems, blocked.len(), same).is_err() {
        engine.log("WARN cannot update Planned inbox card");
        engine.notify(
            "pefleet: Planned inbox unavailable",
            "Check planned-report.json and card permissions",
        );
    }
}

fn card(engine: &Engine, problems: BTreeSet<&str>, count: usize, same: bool) -> Done {
    let mut message = None;
    if !problems.is_empty() {
        let why = problems.into_iter().collect::<Vec<_>>().join(". ");
        message = Some(Text::read(
            &json!({
                "title":"Check Planned intake",
                "about":format!("{count} blocked entries. {why}."),
                "decide":"Repair the cause or move unwanted work out of Planned. Answering here grants no permission.",
                "recommend":"Run issues --planned and check planned-report.json. The daemon retries automatically.",
                "unsure":"An incomplete scan may be missing entries. Check the board before changing trust."
            }),
            false,
        )?);
    }
    notice(engine, "planned-intake", SOURCE, message, same)
}

pub(super) fn notice(
    engine: &Engine,
    name: &str,
    source: &str,
    message: Option<Text>,
    same: bool,
) -> Done {
    let s = &engine.settings;
    let place = cards::Place::of(s)?;
    let cards = cards::Cards::of(s.given.as_ref())?;
    let mut card = place.card(name, false, now());
    card.from = source.into();
    if let Some(text) = message {
        card.text = text;
    }
    // A generated notice cannot be rewritten in response to a style checker.
    // Like other program cards, it carries no authority to change the queue.
    let locked = cards.lock(|| engine.is_over())?;
    if engine.is_over() {
        return Ok(());
    }
    if let Some(open) = cards.look(&card)? {
        if open.from != source {
            return told("another card uses this name");
        }
        if card.text.title.is_empty() {
            return Ok(locked.close(&open, None, now())?);
        }
        if open.text == card.text && (same || open.answers.is_empty()) {
            return Ok(());
        }
        if same {
            card.answers = open.answers;
            card.asked_at = open.asked_at;
        } else {
            // Keep the old answers in history without leaving a second notification.
            locked.close(&open, None, now())?;
        }
    } else if card.text.title.is_empty()
        || (same
            && cards
                .last_closed(&card)?
                .is_some_and(|c| c.from == source && c.text == card.text))
    {
        return Ok(());
    }
    locked.write(&card)?;
    Ok(())
}
