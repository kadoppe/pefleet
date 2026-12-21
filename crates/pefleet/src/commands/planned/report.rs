//! A replaceable observation, never a reservation. Only the queue decides whether to add.
use super::*;
use crate::shown::visible;
use pefleet_kernel::cards::Text;

const REPORT: &str = "planned-report.json";
const SOURCE: &str = "pefleet Planned intake";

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
        for row in &scan.rows {
            let line = format!(
                "{} {} {} {} {} {} {} {}",
                text(&row["entry"]),
                text(&row["item"]),
                text(&row["url"]),
                text(&row["kind"]),
                text(&row["state"]),
                text(&row["by"]),
                text(&row["reason"]),
                if row["by"].is_string() {
                    String::new()
                } else {
                    text(&row["goal"])
                }
            );
            let line = if let Some(follow) = row.get("follow_up") {
                format!("{} {}", line.trim_end(), follow)
            } else {
                line
            };
            say(&visible(line.trim_end().as_bytes()));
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
