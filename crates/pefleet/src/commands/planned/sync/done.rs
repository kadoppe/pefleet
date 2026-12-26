//! On demand only. Neither the mirror nor an inbox answer authorizes a close.
use super::*;

const READ: &str = "incomplete scan, check Project access, issue and sub-issues";
const BLOCK: &str = "check the issue and private project-close.json approval";
const UNCERTAIN: &str = "close uncertain, inspect the issue before any manual action";

fn ask(e: &Engine, g: &Grant, op: &str, row: &Value, guard: Value) -> ResultOf<Value> {
    g.check(e)?;
    let provider = g.writer.strip_suffix("/project-status").ok_or(CONFIGURE)?;
    let name = format!("{provider}/project-close");
    let path = e.settings.dir.join("extensions").join(&name);
    if files::find(&e.settings, "extensions", &name).as_ref() != Some(&path) || path.is_symlink() {
        return Err(CONFIGURE);
    }
    let q = json!({"row":row,"guard":guard});
    let out = extension::ask_once(
        &e.settings,
        &path,
        op,
        &q.to_string(),
        Duration::from_secs(45),
    )
    .map_err(|_| READ)?;
    if !matches!(out.end, End::Exited(0)) {
        return Err(READ);
    }
    serde_json::from_slice(&out.out).map_err(|_| READ)
}

fn sent(e: &Engine, id: &str) -> ResultOf<bool> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
    {
        return Err(READ);
    }
    e.settings
        .home
        .join(format!("project-close-{id}.sent"))
        .try_exists()
        .map_err(|_| STORAGE)
}

fn scan_board(
    e: &Engine,
    g: &Grant,
    policy: &str,
    wanted: Option<&str>,
    scan: &mut Scan,
) -> ResultOf<()> {
    let work = work(e, true)?;
    let state = Receipts::load(e, g, &work)?;
    let (names, rows) = g.inventory(e)?;
    scan.header = json!({"type":"binding","binding":g,"names":names,"policy":policy});
    let mut seen = BTreeSet::new();
    let mut duplicates = BTreeSet::new();
    for row in &rows {
        for key in ["entry", "item", "url"] {
            let id = row[key].as_str().ok_or(READ)?;
            if !id.is_empty() && !seen.insert((key, id)) {
                duplicates.insert((key, id));
            }
        }
    }
    let mut incomplete = false;
    for live in &rows {
        if live["option"] != g.done {
            continue;
        }
        if live["state"] == "unknown" {
            incomplete = true;
            continue;
        }
        let item = live["item"].as_str().ok_or(READ)?;
        let entry = live["entry"].as_str().ok_or(READ)?;
        let duplicate = ["entry", "item", "url"]
            .iter()
            .any(|k| duplicates.contains(&(*k, live[*k].as_str().unwrap_or(""))));
        if live["state"] == "closed" && wanted == Some(item) && !duplicate {
            scan.rows
                .push(json!({"item":item,"url":live["url"],"status":"already closed"}));
        }
        if live["state"] != "issue" {
            continue;
        }
        let w = work.get(item);
        let mut row = json!({"type":"issue","binding":g,"policy":policy,"entry":entry,"item":item,"url":live["url"],"work":w});
        let mut gaps = vec![];
        if duplicate {
            gaps.push("ambiguous entries")
        }
        match w {
            None => gaps.push("no linked goal"),
            Some(w) => {
                if w.url != live["url"]
                    || w.entry.as_deref().is_some_and(|v| v != entry)
                    || state.pins.get(item).is_some_and(|p| p.entry != entry)
                {
                    gaps.push("issue address or entry changed")
                }
                if w.target != "Done" || w.finished.is_none() {
                    gaps.push(w.reason)
                }
            }
        }
        match ask(e, g, "inspect", &row, Value::Null) {
            Ok(facts) => {
                let id = facts["issue"]["id"].as_str().ok_or(READ)?;
                if sent(e, id)? {
                    gaps.push("previous close uncertain or issue reopened")
                }
                row["evidence"] = facts;
                for why in row["evidence"]["missing"].as_array().ok_or(READ)? {
                    gaps.push(why.as_str().ok_or(READ)?);
                }
            }
            Err(_) => {
                incomplete = true;
                gaps.push(READ)
            }
        }
        let status = if gaps.is_empty() { "ready" } else { "blocked" };
        let reason = gaps.join(", ");
        row["status"] = json!(status);
        row["reason"] = json!(reason);
        scan.rows.push(row);
    }
    if incomplete {
        return Err(READ);
    }
    scan.complete = true;
    Ok(())
}

fn close(e: &Engine, g: &Grant, scan: &mut Scan, item: &str) -> ResultOf<()> {
    let mut rows = scan.rows.iter_mut().filter(|r| r["item"] == item);
    let row = rows.next().ok_or("no matching Done issue")?;
    if rows.next().is_some() {
        return Err("ambiguous entries");
    }
    if row["status"] == "already closed" {
        return Ok(());
    }
    let s = &e.settings;
    if row["status"] != "ready"
        || s.queue != s.home.join("queue.json")
        || read_private::<Value>(s, "project-close.json")?.as_ref() != Some(row)
    {
        return Err(BLOCK);
    }
    // No queue lock across a network call. The helper checks for replacement
    // again after its live read and before spending the one-shot approval.
    let pid = std::process::id();
    let mut guard = json!({"pid":pid});
    for name in ["queue.json", GRANT, CONFIG] {
        let m = s.home.join(name).metadata().map_err(|_| STORAGE)?;
        guard[name] = json!([m.dev(), m.ino(), m.ctime(), m.ctime_nsec(), m.len()]);
    }
    let fresh = work(e, true)?;
    if json!(fresh.get(item)) != row["work"] {
        return Err("work changed during scan");
    }
    // Only this command can attest that the guard belongs to the reviewed
    // generation. The helper must not accept new file stamps on stdin alone.
    let intent = format!("project-close-{pid}.intent");
    report::save(e, &intent, &json!({"row":row,"guard":guard})).map_err(|_| STORAGE)?;
    let result = ask(e, g, "close", row, guard);
    let _ = fs::remove_file(s.home.join(intent));
    if let Ok(status) = result {
        row["status"] = status;
        if row["status"] == "closed" {
            return Ok(());
        }
        return Err("check fixed token, permissions and fresh evidence");
    }
    let id = row["evidence"]["issue"]["id"].as_str().ok_or(READ)?;
    if sent(e, id)? {
        row["status"] = json!("uncertain");
        Err(UNCERTAIN)
    } else {
        row["status"] = json!("refused");
        Err("final check failed, preview again")
    }
}

fn notify(e: &Engine, scan: &Scan, policy: &str, wanted: Option<&str>) -> Done {
    let mut reasons = BTreeSet::new();
    let problem = scan.problem.unwrap_or("");
    for row in &scan.rows {
        if row["status"] == "blocked" {
            reasons.insert(format!("{} {}", text(&row["item"]), text(&row["reason"])));
        }
    }
    let message = if reasons.is_empty() && problem.is_empty() {
        None
    } else {
        let why = reasons
            .iter()
            .take(4)
            .cloned()
            .collect::<Vec<_>>()
            .join(". ");
        Some(Text::read(
            &json!({
                "title":"Check project-done",
                "about":format!("{} ({policy}) {problem}. {} blocked. {why}",wanted.unwrap_or("Done"),reasons.len()),
                "decide":"Check the whole issue and its children. An answer grants no permission.",
                "recommend":"Run issues --project-done with the same release policy for all findings.",
                "unsure":"An interrupted close may already have succeeded. Never retry by deleting a record."
            }),
            false,
        )?)
    };
    report::notice(e, "project-done", "pefleet project done", message, false)
}

pub(in crate::commands) fn run(e: &Engine, args: &[&str]) -> Done {
    let ["--project-done", rest @ ..] = args else {
        return told("expected issues --project-done");
    };
    let (policy, rest) = match rest {
        ["--landed-only", rest @ ..] => ("landed-only", rest),
        ["--release", tag, rest @ ..] if tag.starts_with('v') => (*tag, rest),
        _ => ("release-required", rest),
    };
    let wanted = match rest {
        [] | ["--notify"] => None,
        ["--approve-close", item] => Some(*item),
        _ => {
            return told(
                "usage: issues --project-done [--release TAG | --landed-only] [--notify | --approve-close ITEM]",
            );
        }
    };
    need_queue(e)?;
    let mut scan = Scan::default();
    let result = grant(&e.settings).and_then(|g| {
        let g = g.ok_or(CONFIGURE)?;
        scan_board(e, &g, policy, wanted, &mut scan)?;
        if let Some(item) = wanted {
            close(e, &g, &mut scan, item)?
        }
        Ok(())
    });
    scan.problem = result.err();
    if let (Some(item), Err(why)) = (wanted, result) {
        for row in scan
            .rows
            .iter_mut()
            .filter(|r| r["item"] == item && r["status"] == "ready")
        {
            row["status"] = json!("refused");
            row["reason"] = json!(why);
        }
    }
    report::show(&scan, true);
    if rest == ["--notify"] || (wanted.is_some() && result.is_err()) {
        notify(e, &scan, policy, wanted)?
    }
    if let Err(why) = result {
        return told(why);
    }
    Ok(())
}
