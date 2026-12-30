//! One daemon owns the receipts. Preview runs the same comparison on a private copy.
use super::*;
use crate::{drivers::program::End, extension, shown::visible};
use pefleet_kernel::{cards::Text, issues::WorkOnIssue};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::os::unix::fs::MetadataExt;

pub(in crate::commands) mod done;

const GRANT: &str = "project-sync.json";
const STATE: &str = "project-sync-state.json";
const MARKER: &str = "project-sync-started";
const REPORT: &str = "project-sync-report.json";
const ACCESS: &str = "check tracker access, viewer and Project IDs";
const STORAGE: &str = "check project-sync-state.json and its permissions";
const CONFIGURE: &str = "check private project-sync.json, planned.json and shipped extensions";
type Work = BTreeMap<String, WorkOnIssue>;
type ResultOf<T> = Result<T, Problem>;

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Grant {
    version: u32,
    enabled: bool,
    writer: String,
    host: String,
    repo: String,
    viewer: String,
    selection: Selection,
    building: String,
    review: String,
    done: String,
}

fn read_private<T: serde::de::DeserializeOwned>(s: &Settings, name: &str) -> ResultOf<Option<T>> {
    let mut f = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(s.home.join(name))
    {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(STORAGE),
    };
    let m = f.metadata().map_err(|_| STORAGE)?;
    // SAFETY: geteuid takes no arguments and has no preconditions.
    if !m.is_file() || m.mode() & 0o077 != 0 || m.uid() != unsafe { libc::geteuid() } {
        return Err(STORAGE);
    }
    let mut data = String::new();
    f.read_to_string(&mut data).map_err(|_| STORAGE)?;
    serde_json::from_str(&data).map(Some).map_err(|_| STORAGE)
}

fn grant(s: &Settings) -> ResultOf<Option<Grant>> {
    read_private(s, GRANT).map_err(|_| CONFIGURE)
}

impl Grant {
    fn check(&self, engine: &Engine) -> ResultOf<PathBuf> {
        ready(engine)?;
        let s = &engine.settings;
        let provider = s.tracker.strip_prefix("tracker/").ok_or(CONFIGURE)?;
        let ids = [
            &self.building,
            &self.review,
            &self.done,
            &self.selection.option,
        ];
        if self.version != 1
            || self.viewer.is_empty()
            || provider.is_empty()
            || !provider.bytes().all(|c| c.is_ascii_alphanumeric())
            || self.writer != format!("{provider}/project-status")
            || grant(s)?.as_ref() != Some(self)
            || binding(s)?.is_none_or(|b| b.selection != self.selection)
            || ids.iter().enumerate().any(|(i, id)| {
                id.is_empty() || !id.bytes().all(|c| c.is_ascii_graphic()) || ids[..i].contains(id)
            })
        {
            return Err(CONFIGURE);
        }
        for name in [&s.tracker, &self.writer] {
            let shipped = s.dir.join("extensions").join(name);
            if files::find(s, "extensions", name).as_ref() != Some(&shipped) || shipped.is_symlink()
            {
                return Err(CONFIGURE);
            }
        }
        Ok(s.dir.join("extensions").join(&self.writer))
    }

    fn request(
        &self,
        e: &Engine,
        cursor: &Value,
        entry: Option<&str>,
        change: Option<Value>,
    ) -> ResultOf<Value> {
        self.send(e, &self.check(e)?, cursor, entry, change)
    }

    fn send(
        &self,
        e: &Engine,
        path: &Path,
        cursor: &Value,
        entry: Option<&str>,
        change: Option<Value>,
    ) -> ResultOf<Value> {
        let op = if change.is_some() {
            "assign"
        } else {
            "inventory"
        };
        let q = json!({"selection":self.selection,"host":self.host,"repo":self.repo,"viewer":self.viewer,
            "building":self.building,"review":self.review,"done":self.done,"cursor":cursor,"entry":entry,"change":change});
        let out = extension::ask_once(
            &e.settings,
            path,
            op,
            &q.to_string(),
            Duration::from_secs(20),
        )
        .map_err(|_| ACCESS)?;
        if !matches!(out.end, End::Exited(0)) {
            return Err(ACCESS);
        }
        serde_json::from_slice(&out.out).map_err(|_| ACCESS)
    }

    fn inventory(&self, e: &Engine) -> ResultOf<(Value, Vec<Value>)> {
        let mut cursor = Value::Null;
        let mut seen = BTreeSet::new();
        let mut rows = vec![];
        let mut header = Value::Null;
        loop {
            let page = self.request(e, &cursor, None, None)?;
            let names = json!({"field":page["field"],"options":page["names"]});
            if !cursor.is_null() && header != names {
                return Err(ACCESS);
            }
            header = names;
            rows.extend_from_slice(page["rows"].as_array().ok_or(ACCESS)?);
            match page.get("next") {
                Some(Value::Null) => return Ok((header, rows)),
                Some(Value::String(c)) if !c.is_empty() && seen.insert(c.clone()) => {
                    cursor = json!(c)
                }
                _ => return Err(ACCESS),
            }
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipts {
    grant: Grant,
    historical: BTreeMap<String, u64>,
    pins: BTreeMap<String, Pin>,
    after: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    entry: String,
    expected: String,
    pending: Option<(String, u64)>,
    manual: bool,
}

impl Receipts {
    fn load(e: &Engine, g: &Grant, work: &Work) -> ResultOf<Self> {
        let mut pin = g.clone();
        pin.enabled = false;
        let s = &e.settings;
        if let Some(saved) = read_private::<Self>(s, STATE)? {
            if saved.grant != pin {
                return Err("restore the original binding or restage sync while stopped");
            }
            let targets = [&g.building, &g.review, &g.done];
            let mut entries = BTreeSet::new();
            for (item, pin) in &saved.pins {
                let w = work.get(item).ok_or(STORAGE)?;
                if pin.entry.is_empty()
                    || !entries.insert(&pin.entry)
                    || saved.historical.contains_key(item)
                    || (pin.expected != g.selection.option && !targets.contains(&&pin.expected))
                    || pin.pending.as_ref().is_some_and(|(target, generation)| {
                        !targets.contains(&target)
                            || *target == pin.expected
                            || *generation > w.generation
                    })
                {
                    return Err(STORAGE);
                }
            }
            if saved
                .historical
                .iter()
                .any(|(item, generation)| work.get(item).is_none_or(|w| w.generation < *generation))
            {
                return Err(STORAGE);
            }
            return Ok(saved);
        }
        if !matches!(s.home.join(MARKER).symlink_metadata(),Err(err) if err.kind()==ErrorKind::NotFound)
        {
            return Err(STORAGE);
        }
        let historical = work
            .iter()
            .filter(|(_, w)| !w.active)
            .map(|(k, w)| (k.clone(), w.generation))
            .collect();
        Ok(Self {
            grant: pin,
            historical,
            pins: BTreeMap::new(),
            after: String::new(),
        })
    }

    fn save(&self, e: &Engine) -> ResultOf<()> {
        ready(e)?;
        report::save(e, STATE, &json!(self)).map_err(|_| STORAGE)?;
        let marker = e.settings.home.join(MARKER);
        if !marker.exists() {
            report::save(e, MARKER, &json!(1)).map_err(|_| STORAGE)?;
        }
        Ok(())
    }
}

fn work(e: &Engine, preview: bool) -> ResultOf<Work> {
    let q = if preview {
        e.store.read().ok().filter(|q| q.check_usable().is_ok())
    } else {
        e.look()
    };
    q.ok_or("check queue")?
        .issue_work(&e.settings.kernel, crate::asleep::moment(now()))
        .map_err(|_| "check queue and taken history")
}

pub(super) struct Mirror {
    initial: ResultOf<Grant>,
    last: Option<Work>,
    due: i64,
    initialized: bool,
}

impl Mirror {
    pub(super) fn new(s: &Settings) -> Option<Self> {
        let initial = match grant(s) {
            Ok(Some(g)) if g.enabled => Ok(g),
            Err(why) => Err(why),
            _ => return None,
        };
        Some(Self {
            initial,
            last: None,
            due: 0,
            initialized: false,
        })
    }
    fn start(&self, e: &Engine) -> ResultOf<()> {
        let g = self.initial.as_ref().map_err(|why| *why)?;
        g.check(e)?;
        Receipts::load(e, g, &work(e, false)?)?.save(e)
    }
    pub(super) fn baseline(&mut self, e: &Engine) {
        if !self.initialized && now() >= self.due {
            match self.start(e) {
                Ok(()) => self.initialized = true,
                Err(problem) => {
                    self.due = now() + 300;
                    publish(e, &Scan::failed(problem));
                }
            }
        }
    }
    pub(super) fn run(&mut self, e: &Engine) {
        if !self.initialized || ready(e).is_err() {
            return;
        }
        let Ok(g) = &self.initial else { return };
        let current = work(e, false);
        if now() < self.due && (self.last.is_none() || current.as_ref().ok() == self.last.as_ref())
        {
            return;
        }
        let mut scan = Scan::default();
        if let Err(why) = current
            .as_ref()
            .map_err(|why| *why)
            .and_then(|w| reconcile(e, g, w, false, &mut scan))
        {
            scan.problem = Some(why);
            scan.complete = false;
        }
        self.last = if scan.problem.is_none() {
            current.ok()
        } else {
            None
        };
        let more = scan.rows.iter().any(|r| r["reason"] == "next batch");
        self.due = now()
            + if more && scan.problem.is_none() {
                1
            } else {
                300
            };
        if ready(e).is_ok() {
            publish(e, &scan);
        }
    }
}

pub(in crate::commands) fn preview(e: &Engine, args: &[&str]) -> Done {
    let json = match args {
        ["--project-sync"] => false,
        ["--project-sync", "--json"] | ["--json", "--project-sync"] => true,
        _ => return told("usage: issues --project-sync [--json]"),
    };
    need_queue(e)?;
    let mut scan = Scan::default();
    let result = grant(&e.settings).and_then(|g| {
        let g = g.ok_or("stage project-sync.json first")?;
        reconcile(e, &g, &work(e, true)?, true, &mut scan)
    });
    scan.problem = result.err();
    if json {
        report::show(&scan, true)
    } else {
        say(&format!(
            "Project status preview (read only) {}",
            scan.header
        ));
        for row in &scan.rows {
            let field = |key: &str| row[key].as_str().unwrap_or("-");
            let w = &row["work"];
            let mut line = format!(
                "{} {} {} {}  {} ({})",
                field("action"),
                field("entry"),
                field("item"),
                field("url"),
                field("old_name"),
                field("old")
            );
            if row["action"] == "change" {
                line += &format!(" -> {} ({})", field("target_name"), field("target"));
            }
            line += &format!("  {}", field("reason"));
            if let Some(expected) = row["expected"].as_str() {
                line += &format!("  expected {expected}");
            }
            if let Some(goals) = w["goals"].as_str() {
                line += &format!("  {goals}  {}  {}", text(&w["target"]), text(&w["reason"]));
            }
            if let Some(next) = row["inspection"]["next"].as_str() {
                line += &format!(
                    "  no active goal, {} {}. Owner: {next}",
                    row["inspection"]["kind"].as_str().unwrap_or("-"),
                    row["inspection"]["parts"]
                );
            } else if row["reason"] == "no linked goal"
                && row["old"] == scan.header["grant"]["building"]
            {
                line += "  No queue evidence. Check identity, history and work outside this queue.";
            }
            say(&visible(line.as_bytes()));
        }
        let idle = inspections(&scan);
        if !idle.is_empty() {
            say(&format!(
                "Idle Building entries to inspect ({})",
                idle.len()
            ));
            for (item, url) in idle {
                say(&visible(format!("  {item} {url}").as_bytes()));
            }
        }
        say(&format!(
            "{} entries, complete = {}",
            scan.rows.len(),
            scan.complete
        ));
    }
    if let Some(why) = scan.problem {
        return told(why);
    }
    Ok(())
}

/// A suggestion for the owner. It never changes the mirror's decision.
fn describe(out: &mut Value, w: &WorkOnIssue) {
    if w.active || w.needs_owner || w.target != "Building" {
        return;
    }
    // The map has only one slot per ID, even if several admissions used it.
    let (kind, next) = if w.generation != w.parts.len() as u64
        || w.parts
            .values()
            .any(|s| !matches!(s.as_str(), "plan" | "unconfirmed" | "done" | "whole"))
    {
        (
            "missing",
            "Recover missing history and inspect removed work before deciding what remains.",
        )
    } else if w.parts.values().all(|s| s == "plan") {
        (
            "plan",
            "Only planning is recorded. Check for implementation and existing children first.",
        )
    } else {
        (
            "unconfirmed",
            "Compare each requirement with landed changes and tests. Reuse an existing child for a gap. If verified complete without a gate, move this entry manually.",
        )
    };
    out["inspection"] = json!({"kind":kind,"parts":w.parts,"next":next});
}

/// Count observed Building entries, never a proposal or a suspended pin.
fn inspections(scan: &Scan) -> BTreeMap<&str, &str> {
    let mut idle = BTreeMap::new();
    if scan.complete {
        for row in &scan.rows {
            if row["inspection"].is_object()
                && (row["old"] == scan.header["grant"]["building"] || row["action"] == "changed")
                && let (Some(item), Some(url)) = (row["item"].as_str(), row["url"].as_str())
            {
                idle.insert(item, url);
            }
        }
    }
    idle
}

fn reconcile(e: &Engine, g: &Grant, work: &Work, preview: bool, scan: &mut Scan) -> ResultOf<()> {
    let mut state = Receipts::load(e, g, work)?;
    scan.header = json!({"type":"binding","grant":g});
    let (names, mut rows) = g.inventory(e)?;
    scan.header["names"] = names.clone();
    let mut keys = BTreeSet::new();
    let mut duplicate = BTreeSet::new();
    let mut missing: BTreeSet<_> = work.keys().cloned().collect();
    for row in &rows {
        for key in ["entry", "item", "url"] {
            let id = row[key].as_str().ok_or(ACCESS)?;
            if !id.is_empty() && !keys.insert((key, id.to_owned())) {
                duplicate.insert((key, id.to_owned()));
            }
        }
    }
    rows.sort_by_key(|r| {
        let id = text(&r["entry"]);
        (id <= state.after, id)
    });
    let mut changes = Vec::new();
    for row in rows {
        let item = text(&row["item"]);
        missing.remove(&item);
        let entry = text(&row["entry"]);
        let mut out = json!({"type":"entry","item":item,"entry":entry,"url":row["url"],"old":row["option"],"old_name":names["options"].get(text(&row["option"])),"action":"skip"});
        let w = work.get(&item);
        out["work"] = json!(w);
        let ambiguous = ["entry", "item", "url"]
            .iter()
            .any(|key| duplicate.contains(&(*key, text(&row[*key]))));
        let why = if ambiguous {
            out["action"] = json!("blocked");
            "ambiguous entries"
        } else if row["state"] != "issue" {
            if row["state"] == "unknown" {
                out["action"] = json!("blocked");
            }
            row["state"].as_str().ok_or(ACCESS)?
        } else if let Some(w) = w {
            if row["url"] != w.url
                || w.entry.as_ref().is_some_and(|id| id != &entry)
                || state.pins.get(&item).is_some_and(|p| p.entry != entry)
            {
                out["action"] = json!("blocked");
                "issue address or pinned entry changed"
            } else if !w.active && state.historical.get(&item) == Some(&w.generation) {
                if row["option"] == g.building {
                    describe(&mut out, w);
                }
                "historical"
            } else {
                state.historical.remove(&item);
                let target = match w.target {
                    "Building" => &g.building,
                    "Review" => &g.review,
                    "Done" => &g.done,
                    _ => return Err(CONFIGURE),
                };
                out["target"] = json!(target);
                out["target_name"] = names["options"][target].clone();
                let pin = state.pins.entry(item.clone()).or_insert_with(|| Pin {
                    entry: entry.clone(),
                    expected: g.selection.option.clone(),
                    pending: None,
                    manual: false,
                });
                if let Some((pending, _)) = pin.pending.take()
                    && row["option"] == pending
                {
                    pin.expected = pending;
                }
                out["expected"] = json!(pin.expected);
                pin.manual = row["option"] != pin.expected;
                if !pin.manual {
                    describe(&mut out, w);
                }
                if pin.manual {
                    "manual move, restore expected status to resume"
                } else if &pin.expected == target {
                    "equal"
                } else if changes.len() == 20 {
                    "next batch"
                } else {
                    out["action"] = json!("change");
                    changes.push((scan.rows.len(), row.clone(), w, target));
                    w.reason
                }
            }
        } else {
            "no linked goal"
        };
        out["reason"] = json!(why);
        scan.rows.push(out);
    }
    for item in missing {
        let w = &work[&item];
        let pinned = state.pins.get(&item).map(|p| &p.entry).or(w.entry.as_ref());
        let blocked = pinned.is_some() && !state.historical.contains_key(&item);
        scan.rows.push(json!({"type":"entry","item":item,"entry":pinned,"url":w.url,"work":w,"action":if blocked{"blocked"}else{"skip"},"reason":"missing entry"}));
    }
    scan.complete = true;
    if preview {
        return Ok(());
    }
    // Pin all observed identities before even the first request can time out.
    state.save(e)?;
    for (index, row, w, target) in changes {
        let out = &mut scan.rows[index];
        let result = dispatch(e, g, &mut state, &row, w, target, &names);
        match result {
            Ok(true) => out["action"] = json!("changed"),
            Ok(false) => {
                out.as_object_mut().expect("entry").remove("inspection");
                out["action"] = json!("deferred");
                out["reason"] = json!("changed before dispatch");
            }
            Err(why) => {
                out.as_object_mut().expect("entry").remove("inspection");
                out["action"] = json!("blocked");
                out["reason"] = json!(why);
                scan.complete = false;
                return Err(why);
            }
        }
    }
    Ok(())
}

fn dispatch(
    e: &Engine,
    g: &Grant,
    state: &mut Receipts,
    row: &Value,
    w: &WorkOnIssue,
    target: &str,
    names: &Value,
) -> ResultOf<bool> {
    let entry = row["entry"].as_str().ok_or(ACCESS)?;
    let item = row["item"].as_str().ok_or(ACCESS)?;
    let inspect = || g.request(e, &Value::Null, Some(entry), None);
    let current = inspect()?;
    if current["rows"] != json!([row])
        || current["names"] != names["options"]
        || current["field"] != names["field"]
        || work(e, false)?.get(item) != Some(w)
    {
        return Ok(false);
    }
    state.after = entry.into();
    state.pins.get_mut(item).ok_or(STORAGE)?.pending = Some((target.into(), w.generation));
    state.save(e)?;
    // Keep known pre-send failures distinct from ambiguous replies.
    let valid = g
        .check(e)
        .and_then(|path| Ok((path, work(e, false)?.get(item) == Some(w))));
    let path = match valid {
        Ok((path, true)) => path,
        other => {
            state.pins.get_mut(item).ok_or(STORAGE)?.pending = None;
            state.save(e)?;
            return other.map(|_| false);
        }
    };
    let change = json!({"expected":row["option"],"target":target});
    let answer = g.send(e, &path, &Value::Null, Some(entry), Some(change));
    let mut expected = row.clone();
    expected["option"] = json!(target);
    // A lost response can still have changed the board.
    if inspect()?["rows"] == json!([expected]) {
        let pin = state.pins.get_mut(item).ok_or(STORAGE)?;
        pin.pending = None;
        pin.expected = target.into();
        state.save(e)?;
        return Ok(true);
    }
    answer?;
    Err("status unconfirmed, check the pinned entry")
}

fn publish(e: &Engine, scan: &Scan) {
    let old: Value = private(&e.settings, REPORT)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let mut problems = BTreeSet::new();
    for row in &scan.rows {
        if row["action"] == "blocked" {
            problems.insert(format!("{} {}", text(&row["entry"]), text(&row["reason"])));
        }
    }
    if let Some(why) = scan.problem {
        problems.insert(why.into());
    }
    let mut data = json!({"at":now(),"complete":scan.complete,"header":scan.header,"rows":scan.rows,"problems":problems, "inspections":inspections(scan)});
    if !scan.complete {
        data["last_complete"] = if old["complete"] == true {
            old.clone()
        } else {
            old["last_complete"].clone()
        };
    }
    if report::save(e, REPORT, &data).is_err() {
        problems.insert("check report permissions".into());
    }
    let same = old["problems"] == json!(problems);
    let message = if problems.is_empty() {
        None
    } else {
        let why = scan
            .problem
            .unwrap_or("Check blocked entries and the selected field.");
        let Ok(message) = Text::read(
            &json!({
                "title":"Check project-sync",
                "about":format!("{} problems. {why}",problems.len()),
                "decide":"Check the binding, permissions and existing entries. An answer grants no authority.",
                "recommend":"Run issues --project-sync and inspect project-sync-report.json. Transient failures retry automatically.",
                "unsure":"A lost response can mean the status already changed. Check before editing."
            }),
            false,
        ) else {
            return;
        };
        Some(message)
    };
    if report::notice(e, "project-sync", "pefleet project sync", message, same).is_err() && !same {
        e.log("WARN check project-sync inbox permissions");
    }
}

/// Read only a saved observation for this binding. Never poll a tracker from inbox.
pub(in crate::commands) fn inbox(s: &Settings) -> Option<Value> {
    s.check_home().ok()?;
    let g = grant(s).ok()??;
    if !g.enabled || binding(s).ok()??.selection != g.selection {
        return None;
    }
    let report = read_private::<Value>(s, REPORT).ok()??;
    if report["complete"] != true || report["header"]["grant"] != json!(g) {
        return None;
    }
    let count = report["inspections"].as_object()?.len();
    let at = report["at"].as_i64()?;
    (count > 0 && at > 0).then(|| json!({"count":count,"at":at}))
}
