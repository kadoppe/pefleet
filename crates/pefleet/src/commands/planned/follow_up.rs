//! Local dispositions for taken items. The cards lock protects receipts too.
//! The queue alone records whether a goal was admitted.
use super::*;
use crate::card_check;
use pefleet_kernel::cards::{Card, Kind, Text};
use pefleet_kernel::issues::WorkOnIssue;
use serde::{Deserialize, Serialize};
use std::os::unix::fs::MetadataExt;

const SOURCE: &str = "pefleet Planned follow-up";
const CHECK: &str = "check Planned follow-up receipt and card before acting";
type ResultOf<T> = Result<T, Problem>;

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Creating,
    Notice,
    Away,
    Propose,
    Suspended,
    Decline,
    Defer,
    Child,
    Covered,
    Investigate,
    Attempting,
    Admitted,
    Closed,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    version: u8,
    item: String,
    home: PathBuf,
    admission: Value,
    revision: u64,
    phase: Phase,
    question: Option<Card>,
    // Exact old card, including all answers, until its replacement is durable.
    replacing: Option<Card>,
    until: Option<i64>,
    finding: Value,
    reviewed: Value,
    previous: Value,
}

fn name(item: &str) -> String {
    format!("pf-{}", queues::fingerprint(item.as_bytes()))
}
fn file(item: &str) -> String {
    format!(
        "planned-follow-up-{}.json",
        queues::fingerprint(item.as_bytes())
    )
}

fn admission(snapshot: &Value) -> Value {
    let r = &snapshot["record"];
    json!([r["at"], r["goals"], r["reuse"], r["progress"]["generation"]])
}

fn question(s: &Settings, item: &str) -> ResultOf<Card> {
    let mut q = cards::Place::of(s)
        .map_err(|_| CHECK)?
        .card(&name(item), false, now());
    q.from = SOURCE.into();
    q.rest.insert("planned_item".into(), json!(item));
    Ok(q)
}

impl Receipt {
    fn new(s: &Settings, item: &str, snapshot: &Value) -> Self {
        Self {
            version: 1,
            item: item.into(),
            home: s.home.clone(),
            admission: admission(snapshot),
            revision: 0,
            phase: Phase::Closed,
            question: None,
            replacing: None,
            until: None,
            finding: Value::Null,
            reviewed: Value::Null,
            previous: Value::Null,
        }
    }
    fn save(&self, e: &Engine) -> ResultOf<()> {
        let data = json!(self);
        if data.to_string().len() > 16 * 1024 * 1024 {
            return Err(CHECK);
        }
        report::save(e, &file(&self.item), &data).map_err(|_| CHECK)
    }
    fn advance(&mut self) -> ResultOf<()> {
        self.revision = self.revision.checked_add(1).ok_or(CHECK)?;
        Ok(())
    }
    fn load(s: &Settings, item: &str) -> ResultOf<Option<Self>> {
        let path = s.home.join(file(item));
        let meta = match path.symlink_metadata() {
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            other => other.map_err(|_| CHECK)?,
        };
        if !meta.is_file()
            || meta.len() > 16 * 1024 * 1024
            || meta.mode() & 0o077 != 0
            || meta.uid() != s.home.metadata().map_err(|_| CHECK)?.uid()
        {
            return Err(CHECK);
        }
        let r: Self =
            serde_json::from_str(&private(s, &path).map_err(|_| CHECK)?).map_err(|_| CHECK)?;
        let key = question(s, item)?;
        if r.version != 1
            || r.home != s.home
            || r.item != item
            || r.revision == 0
            || r.question.as_ref().is_some_and(|q| {
                q.name != key.name
                    || q.home != key.home
                    || q.dir != key.dir
                    || q.goal.is_some()
                    || q.to.is_some()
                    || !q.answers.is_empty()
                    || q.from != SOURCE
                    || q.rest.get("planned_item") != Some(&json!(item))
            })
        {
            return Err(CHECK);
        }
        Ok(Some(r))
    }

    // Retry a torn card transition only when both versions are known. Never
    // overwrite a later reply, even one to the question being retired.
    fn recover(&mut self, e: &Engine, c: &cards::Cards, lock: &cards::Locked<'_>) -> ResultOf<()> {
        let Some(old) = &self.replacing else {
            return Ok(());
        };
        let key = question(&e.settings, &self.item)?;
        let open = c.look(&key).map_err(|_| CHECK)?;
        if open.as_ref() == Some(old)
            && old.home == key.home
            && old.name == key.name
            && old.from == SOURCE
            && old.goal.is_none()
            && old.rest.get("planned_item") == key.rest.get("planned_item")
        {
            match &self.question {
                Some(new) => lock.write(new).map_err(|_| CHECK)?,
                None => lock.close(old, None, now()).map_err(|_| CHECK)?,
            }
        } else if open.map(without_answers) != self.question {
            return Err(CHECK);
        }
        self.replacing = None;
        self.save(e)
    }

    fn remember(&mut self, open: Option<&Card>) {
        if !self.finding.is_null() || open.is_some_and(|q| !q.answers.is_empty()) {
            self.previous = json!({"phase":self.phase,"finding":self.finding,"answers":open.map(|q|&q.answers)});
        }
    }
}

fn without_answers(mut q: Card) -> Card {
    q.answers.clear();
    q
}

// Compare all fields except replies. A generic replacement with the same name is foreign.
fn read(s: &Settings, c: &cards::Cards, item: &str) -> ResultOf<(Option<Receipt>, Option<Card>)> {
    let key = question(s, item)?;
    let receipt = Receipt::load(s, item)?;
    let open = c.look(&key).map_err(|_| CHECK)?;
    if let Some(q) = &open {
        let bare = without_answers(q.clone());
        if receipt.as_ref().and_then(|r| r.question.as_ref()) != Some(&bare) {
            return Err(CHECK);
        }
    } else if receipt.is_none() && c.last_closed(&key).map_err(|_| CHECK)?.is_some() {
        return Err(CHECK);
    }
    Ok((receipt, open))
}

fn state(r: Option<&Receipt>, q: Option<&Card>) -> Value {
    json!({"revision":r.map(|r|r.revision),"phase":r.map(|r|r.phase),"question":q,
        "finding":r.map(|r|&r.finding),"previous":r.map(|r|&r.previous),"until":r.and_then(|r|r.until)})
}

pub(super) fn annotate(s: &Settings, item: &str, snapshot: &mut Value) -> ResultOf<()> {
    let c = cards::Cards::of(s.given.as_ref()).map_err(|_| CHECK)?;
    let (r, q) = read(s, &c, item)?;
    snapshot["decision"] = state(r.as_ref(), q.as_ref());
    if let Some(r) = r
        && r.admission == admission(snapshot)
        && snapshot["assessment"]["status"] == "unknown"
    {
        match r.phase {
            Phase::Covered
                if ["current", "head", "base_commit", "context"]
                    .iter()
                    .all(|k| r.reviewed[k] == snapshot[k]) =>
            {
                snapshot["assessment"]["status"] = json!("complete");
                snapshot["assessment"]["reason"] = json!("operator verified coverage");
            }
            Phase::Propose if q.is_some() && r.reviewed == basis(snapshot) => {
                snapshot["assessment"]["status"] = json!("remaining");
                snapshot["assessment"]["reason"] = json!("operator proposed one outcome");
            }
            _ => (),
        }
    }
    Ok(())
}

pub(super) fn assessment(work: &WorkOnIssue, row: &Row, issue: &Issue) -> ResultOf<Value> {
    if work.url != row.url || work.entry.as_ref().is_some_and(|v| v != &row.entry) {
        return Err("check pinned entry and issue address");
    }
    let (status, reason) = if !work.parked.is_empty() {
        ("parked", "resolve parked work first")
    } else if work.active || work.needs_owner {
        ("active", "open work or owner action")
    } else if work.finished.is_some() && issue.edits.is_empty() {
        ("complete", "whole issue reviewed and finished")
    } else {
        ("unknown", "verify current scope against work and tests")
    };
    Ok(
        json!({"status":status,"reason":reason,"generation":work.generation,"parked":work.parked,"reviewed_commit":work.finished}),
    )
}

pub(super) fn inspect(
    e: &Engine,
    b: &Binding,
    entries: &BTreeMap<String, Row>,
    scan: &mut Scan,
    preview: bool,
) {
    let s = &e.settings;
    let mut present = BTreeSet::new();
    for result in &mut scan.rows {
        if e.is_over() {
            return;
        }
        if result["state"] != "taken" || result["kind"] != "issue" {
            continue;
        }
        let row = &entries[&text(&result["entry"])];
        let mut check = || -> ResultOf<Value> {
            let (issue, current) = tracker::current(s, &b.selection, row)
                .map_err(|_| "recheck Planned membership and access")?;
            admit(&issue, &s.tracker_people)
                .map_err(|_| "check open issue, trust and later edits")?;
            ready(e)?;
            b.unchanged(s)?;
            let queue = if preview {
                e.store.read().ok()
            } else {
                e.look()
            }
            .ok_or(CHECK)?;
            let snapshot =
                next::observations(&queue, row).map_err(|_| "check issue history and links")?;
            let work = queue
                .issue_work(&s.kernel, crate::asleep::moment(now()))
                .map_err(|_| CHECK)?;
            let mut view = assessment(work.get(&row.item).ok_or(CHECK)?, row, &issue)?;
            let c = cards::Cards::of(s.given.as_ref()).map_err(|_| CHECK)?;
            let prior = Receipt::load(s, &row.item)?;
            let commits = if prior
                .as_ref()
                .is_some_and(|r| matches!(r.phase, Phase::Covered | Phase::Propose))
            {
                Some(next::revisions(s)?)
            } else {
                None
            };
            let lock = if preview {
                None
            } else {
                Some(c.lock(|| e.is_over()).map_err(|_| CHECK)?)
            };
            if let Some(locked) = &lock {
                present.insert(row.item.clone());
                // The tracker, checkout and cards lock may all have taken time.
                // Never publish over a newer admission or operator decision.
                let latest = e.read().map_err(|_| CHECK)?;
                if next::observations(&latest, row).map_err(|_| CHECK)? != snapshot {
                    return Err("work changed during Planned inspection");
                }
                b.unchanged(s)?;
                let current_receipt = Receipt::load(s, &row.item)?;
                if prior.as_ref().map(|r| r.revision)
                    != current_receipt.as_ref().map(|r| r.revision)
                {
                    return Err("decision changed during Planned inspection");
                }
                if prior.as_ref().is_some_and(|r| r.replacing.is_some()) {
                    let mut current = current_receipt.ok_or(CHECK)?;
                    current.recover(e, &c, locked)?;
                }
            }
            let (r, open) = read(s, &c, &row.item)?;
            let mut r = r.unwrap_or_else(|| Receipt::new(s, &row.item, &snapshot));
            let mut visible = open.is_some();
            let same = r.admission == admission(&snapshot);
            let idle = view["status"] == "unknown";
            let mut fresh = !same || r.revision == 0;
            if same && r.phase == Phase::Defer && r.until.is_some_and(|t| now() >= t) {
                fresh = true
            }
            if same && matches!(r.phase, Phase::Covered | Phase::Propose) {
                let Some((head, base)) = commits else {
                    return Err(CHECK);
                };
                let valid = r.reviewed["current"] == current
                    && r.reviewed["head"] == head
                    && r.reviewed["base_commit"] == base
                    && r.reviewed["context"]["binding"] == json!(b);
                if r.phase == Phase::Covered {
                    if valid && idle {
                        view["status"] = json!("complete");
                        view["reason"] = json!("operator verified coverage")
                    }
                    fresh = !valid;
                } else if !valid
                    || !idle
                    || open.is_none()
                    || !next::matches_work(&snapshot, &r.reviewed)
                {
                    if lock.is_some() {
                        r.phase = Phase::Suspended;
                        r.save(e)?
                    }
                    return Err("proposal changed, reconcile the original card");
                } else {
                    view["status"] = json!("remaining");
                    view["reason"] = json!("operator proposed one outcome");
                }
            }
            if same && matches!(r.phase, Phase::Attempting | Phase::Suspended) {
                return Err(CHECK);
            }
            if let Some(locked) = lock {
                if open.as_ref().is_some_and(|q| !q.answers.is_empty()) && (!same || fresh) {
                    return Err(CHECK);
                }
                if fresh && idle {
                    r.remember(open.as_ref());
                    r.advance()?;
                    r.admission = admission(&snapshot);
                    r.phase = Phase::Creating;
                    r.finding = Value::Null;
                    r.reviewed = Value::Null;
                    r.until = None;
                    let mut q = question(s, &row.item)?;
                    q.rest.insert("planned_notice".into(), json!(r.revision));
                    q.text = Text::read(&json!({
                        "title":"Check remaining work on a Planned issue",
                        "about":format!("{} was taken by {}. No linked work is open.",row.url,text(&result["by"])),
                        "decide":"Ask the personal operator to investigate, defer or decline. No reply here authorizes implementation.",
                        "recommend":format!("Check code, tests and pending changes. Run issues --planned --next {} --json",row.url),
                        "unsure":"Earlier goals may cover some or all of this issue. Missing history cannot settle it."
                    }), false).map_err(|_| CHECK)?;
                    r.question = Some(q);
                    r.replacing = open.clone();
                    r.save(e)?;
                }
                if idle && matches!(r.phase, Phase::Creating | Phase::Away) {
                    if !visible || fresh {
                        locked
                            .write(r.question.as_ref().ok_or(CHECK)?)
                            .map_err(|_| CHECK)?;
                    }
                    visible = true;
                    r.replacing = None;
                    r.phase = Phase::Notice;
                    r.save(e)?;
                } else if let Some(q) = &open
                    && !idle
                    && q.answers.is_empty()
                    && r.phase == Phase::Notice
                {
                    r.phase = Phase::Away;
                    r.save(e)?;
                    locked.close(q, None, now()).map_err(|_| CHECK)?;
                    visible = false;
                }
            }
            if visible {
                view["card"] = json!(name(&row.item))
            }
            if r.revision != 0 {
                view["disposition"] = json!(r.phase);
                view["until"] = json!(r.until)
            }
            Ok(view)
        };
        match check() {
            Ok(view) => {
                present.insert(row.item.clone());
                result["follow_up"] = view;
            }
            Err(why) => {
                result["follow_up"] = json!({"status":"blocked","reason":why});
                result["reason"] = json!(why);
            }
        }
    }
    if !preview && retire(e, &present).is_err() {
        scan.problem = Some(CHECK)
    }
}

fn retire(e: &Engine, present: &BTreeSet<String>) -> ResultOf<()> {
    let s = &e.settings;
    let c = cards::Cards::of(s.given.as_ref()).map_err(|_| CHECK)?;
    // A missing or unreadable card cannot hide a proposal from a complete
    // inventory. Visit every taken item, regardless of failures on other rows.
    let queue = e.look().ok_or(CHECK)?;
    let mut result = Ok(());
    for taken in queue.taken().map_err(|_| CHECK)? {
        if e.is_over() {
            return Err(CHECK);
        }
        if !present.contains(taken.item) && retire_one(e, &c, taken.item).is_err() {
            result = Err(CHECK);
        }
    }
    result
}

fn retire_one(e: &Engine, c: &cards::Cards, item: &str) -> ResultOf<()> {
    let s = &e.settings;
    if !s.home.join(file(item)).try_exists().map_err(|_| CHECK)? {
        return Ok(());
    }
    let locked = c.lock(|| e.is_over()).map_err(|_| CHECK)?;
    let Some(mut r) = Receipt::load(s, item)? else {
        return Ok(());
    };
    if r.phase == Phase::Propose {
        r.phase = Phase::Suspended;
        r.save(e)?;
    }
    if r.phase == Phase::Notice
        && let (_, Some(q)) = read(s, c, item)?
        && q.answers.is_empty()
    {
        r.phase = Phase::Away;
        r.save(e)?;
        locked.close(&q, None, now()).map_err(|_| CHECK)?;
    }
    Ok(())
}

fn basis(snapshot: &Value) -> Value {
    let mut v = snapshot.clone();
    if let Some(o) = v.as_object_mut() {
        o.remove("decision");
        o.remove("assessment");
        o.remove("suggested");
    }
    v
}

pub(super) fn review(e: &Engine, row: &Row, snapshot: &Value, mut finding: Value) -> Done {
    let s = &e.settings;
    let phase = match text(&finding["action"]).as_str() {
        "propose" => Phase::Propose,
        "decline" => Phase::Decline,
        "defer" => Phase::Defer,
        "child" => Phase::Child,
        "covered" => Phase::Covered,
        "investigate" => Phase::Investigate,
        _ => return told("expected propose, decline, defer, child, covered or investigate"),
    };
    let until = match finding.get("until") {
        Some(t) if phase == Phase::Defer && t.as_i64().is_some_and(|v| v > now()) => t.as_i64(),
        Some(_) => return told("until needs a future time in seconds for defer"),
        None => None,
    };
    let proposal = if phase == Phase::Propose {
        let mut q = question(s, &row.item).map_err(String::from)?;
        q.by = e.asker();
        // Make the exact local request visible even when the operator supplied a short summary.
        let mut written = finding["card"].clone();
        let mut decide = written["decide"].as_str().unwrap_or_default().to_owned();
        if decide.trim().is_empty() {
            return told("give the consequence of a yes");
        }
        decide.push_str(&format!("\n{} (one local continuation)", row.url));
        for key in [
            "scope",
            "exclude",
            "remaining",
            "verify",
            "evidence",
            "uncertainty",
            "fits",
        ] {
            decide.push_str(&format!("\n{key} = {}", finding[key]));
        }
        written["decide"] = json!(decide);
        q.text = Text::read(&written, false)?;
        if !q.text.options.is_empty() {
            return told("a Planned proposal needs a yes or no");
        }
        match card_check::check(s, &q.text)? {
            card_check::Checked::Fine => (),
            card_check::Checked::Unknown(why) => complain(&why),
            card_check::Checked::Findings(why) => return told(&why),
        }
        next::recheck(e, row, snapshot)?;
        Some(q)
    } else {
        None
    };
    finding.as_object_mut().expect("finding").remove("card");
    let c = cards::Cards::of(s.given.as_ref())?;
    let lock = c.lock(|| e.is_over())?;
    let (receipt, open) = read(s, &c, &row.item).map_err(String::from)?;
    let current = next::observations(&e.store.read()?, row)?;
    let stopping = matches!(phase, Phase::Defer | Phase::Decline);
    if state(receipt.as_ref(), open.as_ref()) != snapshot["decision"]
        || admission(&current) != admission(snapshot)
        || (!stopping && !next::matches_work(&current, snapshot))
        || e.is_over()
    {
        return told("work or decision changed during review");
    }
    let mut r = receipt.unwrap_or_else(|| Receipt::new(s, &row.item, snapshot));
    if open.as_ref().is_some_and(|q| q.waiting_answer().is_some()) {
        return told("read the latest answer first");
    }
    if phase == Phase::Propose
        && (matches!(
            r.phase,
            Phase::Propose
                | Phase::Suspended
                | Phase::Attempting
                | Phase::Child
                | Phase::Decline
                | Phase::Defer
        ) || open
            .as_ref()
            .is_some_and(|q| q.answers.last().is_some_and(|a| a.answer == Kind::No)))
    {
        return told("reconcile the previous decision first");
    }
    r.remember(open.as_ref());
    r.advance().map_err(String::from)?;
    r.admission = admission(snapshot);
    r.phase = phase;
    r.until = until;
    r.finding = finding;
    r.reviewed = match phase {
        Phase::Propose => basis(snapshot),
        Phase::Covered => {
            json!({"current":snapshot["current"],"head":snapshot["head"],"base_commit":snapshot["base_commit"],"context":snapshot["context"]})
        }
        _ => Value::Null,
    };
    r.question = proposal.map(|mut q| {
        q.rest.insert("planned_proposal".into(), json!(r.revision));
        q
    });
    r.replacing = open;
    r.save(e).map_err(String::from)?;
    if r.replacing.is_some() {
        r.recover(e, &c, &lock).map_err(String::from)?;
    } else if let Some(q) = &r.question {
        lock.write(q)?;
    }
    Ok(())
}

pub(super) struct Admission<'a> {
    lock: cards::Locked<'a>,
    receipt: Receipt,
    open: Option<Card>,
}

impl<'a> Admission<'a> {
    // Called under the queue lock. Never wait for the other lock.
    pub(super) fn begin(
        e: &Engine,
        c: &'a cards::Cards,
        row: &Row,
        snapshot: &Value,
        brief: &Value,
    ) -> Result<Self, Failure> {
        let lock = c.lock(|| true)?;
        let (receipt, open) = read(&e.settings, c, &row.item).map_err(String::from)?;
        if state(receipt.as_ref(), open.as_ref()) != snapshot["decision"] {
            return told("Planned decision changed");
        }
        let mut r = receipt.unwrap_or_else(|| Receipt::new(&e.settings, &row.item, snapshot));
        if r.phase == Phase::Propose {
            let approved = open.as_ref().is_some_and(|q| {
                let [answer] = q.answers.as_slice() else {
                    return false;
                };
                answer.answer == Kind::Yes
                    && answer.taken_at.is_some()
                    && answer.taken_by == e.asker()
            });
            if r.reviewed != basis(snapshot) || r.finding != *brief || !approved {
                return told("need the exact proposal and its freshly taken yes");
            }
        } else if matches!(
            r.phase,
            Phase::Suspended
                | Phase::Attempting
                | Phase::Child
                | Phase::Decline
                | Phase::Defer
                | Phase::Covered
        ) || open.as_ref().is_some_and(|q| !q.answers.is_empty())
            || (r.phase == Phase::Notice && open.is_none())
        {
            return told("reconcile the previous Planned decision first");
        }
        r.advance().map_err(String::from)?;
        r.admission = admission(snapshot);
        r.phase = Phase::Attempting;
        r.finding = brief.clone();
        r.save(e).map_err(String::from)?;
        Ok(Self {
            lock,
            receipt: r,
            open,
        })
    }

    pub(super) fn finish(mut self, e: &Engine, id: &str) -> Result<(), String> {
        if let Some(q) = self.open {
            self.lock.close(&q, Some(&format!("Added {id}")), now())?;
        }
        self.receipt.phase = Phase::Admitted;
        self.receipt.question = None;
        self.receipt.reviewed = Value::Null;
        self.receipt.save(e).map_err(String::from)
    }
}
