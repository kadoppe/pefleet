//! A single, fresh sandbox exchange. Keep the fence independent of ledger
//! readability. The operator supplies reviewed summaries again on retry.
use super::*;
use crate::cards::{self, Cards, Place};
use pefleet_kernel::cards::{Card as Source, Stop};
use std::collections::BTreeSet;

const HOLD: &str = "Migration incomplete. Check the original sandbox, plan, replies and receipts";
const PLAN: &str = "Expected one reviewed mapping per source and the original audience";
const IO: &str = "Cannot verify the migration files";

#[derive(Default, Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Trial {
    audience: String,
    root: String,
    plan: String,
    dispatched: bool,
    confirmed: bool,
    items: BTreeMap<String, Item>,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Item {
    file: String,
    title_hash: String,
    kind: String,
    goal: Option<String>,
    snapshot: Option<String>,
    destination: Option<String>,
    delivery: Value,
    taken: bool,
    intent: bool,
    removed: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    audience: String,
    rows: Vec<Row>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    source: String,
    card: Option<Card>,
}

fn identity(path: &Path, dir: bool) -> Result<String, String> {
    let m = private(path, dir)?;
    if !dir && m.nlink() != 1 {
        return Err(IO.into());
    }
    Ok(format!("{}:{}", m.dev(), m.ino()))
}

fn sync_dir(dir: &Path) -> Result<(), String> {
    File::open(dir)
        .and_then(|f| f.sync_all())
        .map_err(|_| IO.into())
}

fn marker(dir: &Path) -> PathBuf {
    dir.join(".pehq")
}

impl Trial {
    fn validate(&mut self, input: &str) -> Result<Manifest, String> {
        let m: Manifest = serde_json::from_str(input).map_err(|_| PLAN)?;
        if m.audience != self.audience || m.rows.len() != self.items.len() {
            return Err(PLAN.into());
        }
        let mut seen = BTreeSet::new();
        let mut ids = BTreeSet::new();
        for row in &m.rows {
            let item = self.items.get_mut(&row.source).ok_or(PLAN)?;
            if !seen.insert(&row.source) {
                return Err(PLAN.into());
            }
            if item.kind == "answered" {
                if row.card.is_some() {
                    return Err(PLAN.into());
                }
                continue;
            }
            let c = row.card.as_ref().ok_or(PLAN)?;
            Card::parse(&json!(c).to_string())?;
            let expected = if item.kind == "replacement" {
                "question"
            } else {
                &item.kind
            };
            if !ids.insert(&c.id)
                || c.revision != 1
                || c.kind() != expected
                || (item.kind != "replacement"
                    && digest(json!(c)["title"].to_string()) != item.title_hash)
            {
                return Err(PLAN.into());
            }
            item.destination = Some(c.id.clone());
        }
        Ok(m)
    }

    fn report(&self) -> Value {
        let mut moved = 0;
        let mut deleted = 0;
        let mut replacements = 0;
        let mut replies = 0;
        let mut items = vec![];
        for (key, item) in &self.items {
            let n = item.delivery["answers"].as_array().map_or(0, Vec::len);
            replies += n;
            if item.removed {
                match item.kind.as_str() {
                    "answered" => deleted += 1,
                    "replacement" => {
                        deleted += 1;
                        replacements += 1
                    }
                    _ => moved += 1,
                }
            }
            items.push(json!({"source":key,"name_hash":digest(&item.file),"route":item.kind,"answers":n,"removed":item.removed,"destination":item.destination}));
        }
        json!({"version":1,"digest":self.plan,"total":items.len(),"items":items,"transferred":moved,"deleted":deleted,
            "remaining":self.items.len()-moved-deleted,"replacements":replacements,"answers":replies,
            "dispatched":self.dispatched,"confirmed":self.confirmed,"rollback":!self.dispatched})
    }
}

impl Exchange<'_> {
    pub(super) fn migration_complete(&self) -> bool {
        self.data
            .migration
            .as_ref()
            .is_some_and(|t| t.confirmed && t.items.values().all(|i| i.removed))
    }
    fn store_trial(&mut self, t: &Trial) -> Result<(), String> {
        self.data.migration = Some(t.clone());
        self.save()
    }

    fn inspect_sources(&self, dir: &Path) -> Result<BTreeMap<String, Item>, String> {
        let place = Place::of(&self.e.settings)?;
        let queue = self.e.store.read()?;
        let mut items = BTreeMap::new();
        for entry in fs::read_dir(dir).map_err(|_| IO)? {
            let path = entry.map_err(|_| IO)?.path();
            let file = path.file_name().and_then(|s| s.to_str()).ok_or(IO)?;
            if file == "closed" {
                identity(&path, true)?;
                if fs::read_dir(path).map_err(|_| IO)?.next().is_some() {
                    return Err("Use a fresh sandbox without archived cards".into());
                }
                continue;
            }
            if file == ".lock" || file == ".pehq" {
                continue;
            }
            if file.starts_with(".open") && !flock::probe(&path).map_err(|_| IO)? {
                continue;
            }
            if !file.ends_with(".json") {
                return Err(HOLD.into());
            }
            let inode = identity(&path, false)?;
            let bytes = fs::read(&path).map_err(|_| IO)?;
            let c: Source = serde_json::from_slice(&bytes).map_err(|_| HOLD)?;
            if !place.has(&c)
                || file != format!("{}.json", cards::key(&c))
                || c.rest.keys().any(|k| {
                    !matches!(
                        k.as_str(),
                        "clarification_v1"
                            | "wait_id"
                            | "wait_target"
                            | "park_identity"
                            | "observation"
                            | "wait_scan"
                            | "wait_park"
                            | "wait_history"
                            | "until"
                            | "operator_reconciliation"
                    )
                })
                || c.answers
                    .iter()
                    .any(|a| matches!(a.answer, pefleet_kernel::cards::Kind::Other(_)))
            {
                return Err(HOLD.into());
            }
            let goal = c.goal.as_deref();
            let bound = target(self.e, goal)?;
            if let Some(g) = goal
                && (g != c.name || c.stop.is_none() || queue.goal(g).and_then(Stop::of) != c.stop)
            {
                return Err(STALE.into());
            }
            let kind = if !c.answers.is_empty() {
                "answered"
            } else if !c.text.options.is_empty()
                || c.to.is_some()
                || c.with.is_some()
                || c.text.blocks.is_some()
                || c.text.pick.is_some()
                || c.text.yes.is_some()
            {
                "replacement"
            } else if c.text.wait_only == Some(true) {
                "wait"
            } else if c.stop.as_ref().is_some_and(|s| s.gate.is_some()) {
                "review"
            } else {
                "question"
            };
            let snapshot = bound.map(|b| b.snapshot);
            let key = digest(json!([file, inode, digest(bytes), snapshot]).to_string());
            let delivery = json!({"answers":c.answers,"reference":cards::answer_ref(&c,&self.e.settings),
                "asked_at":c.asked_at,"revision":cards::id(&c),"stop":c.stop,"commit":c.commit,"files":c.files,
                "program":c.to,"with":c.with,"worker":c.worker,"by":c.by,"report":c.report,"facts":c.rest});
            items.insert(
                key,
                Item {
                    file: file.into(),
                    title_hash: digest(json!(c.text.title).to_string()),
                    kind: kind.into(),
                    goal: c.goal,
                    snapshot,
                    destination: None,
                    delivery,
                    taken: false,
                    intent: false,
                    removed: false,
                },
            );
        }
        Ok(items)
    }

    fn compare_sources(&self, dir: &Path, t: &Trial) -> Result<(), String> {
        let now = self.inspect_sources(dir)?;
        if now.keys().any(|k| t.items.get(k).is_none_or(|i| i.removed))
            || t.items
                .iter()
                .any(|(k, i)| !i.intent && !now.contains_key(k))
        {
            return Err(HOLD.into());
        }
        Ok(())
    }

    pub fn migrate(&mut self, op: &str, args: &[&str], input: &str) -> Result<Value, String> {
        let sandbox = self
            .e
            .settings
            .sandbox()
            .ok_or("Migration requires PEFLEET_SANDBOX")?;
        self.check()?;
        let dir = sandbox.state().join("cards");
        sandbox.need("migration cards", &dir)?;
        if self.data.timeline.is_some() || self.data.drain {
            return Err(HOLD.into());
        }
        if let ("setup", [audience]) = (op, args) {
            if !exchange_id(audience)
                || self.data.migration.is_some()
                || !self.data.cards.is_empty()
            {
                return Err(HOLD.into());
            }
            let cards = Cards::of(self.e.settings.given.as_ref())?;
            let _guard = cards.lock(|| true)?;
            if !self.inspect_sources(&dir)?.is_empty() {
                return Err("Set up before creating synthetic cards".into());
            }
            let t = Trial {
                audience: audience.to_string(),
                root: identity(&dir, true)?,
                ..Trial::default()
            };
            self.store_trial(&t)?;
            return Ok(t.report());
        }
        let mut t = self
            .data
            .migration
            .clone()
            .ok_or("Run migrate setup in an empty sandbox first")?;
        if t.root != identity(&dir, true)? {
            return Err(HOLD.into());
        }
        let _lock = self.e.lock()?;
        let _cards = flock::reader(&dir.join(".lock"), true).map_err(|_| HOLD)?;
        let fence = marker(&dir);
        if t.plan.is_empty() {
            if fence.try_exists().map_err(|_| IO)? || !self.data.cards.is_empty() {
                return Err(HOLD.into());
            }
            t.items = self.inspect_sources(&dir)?;
            if op == "dry-run" && args.is_empty() {
                return Ok(t.report());
            }
            t.validate(input)?;
            t.plan = digest(
                json!([
                    self.data.owner,
                    self.data.launchers,
                    self.data.producer,
                    t.root,
                    input
                ])
                .to_string(),
            );
            if op == "preflight" && args.is_empty() {
                return Ok(t.report());
            }
            if op != "freeze" || args != [t.plan.as_str()] {
                return Err(PLAN.into());
            }
            self.store_trial(&t)?;
        }
        if op == "freeze" && args == [t.plan.as_str()] && !t.dispatched {
            self.compare_sources(&dir, &t)?;
            if !fence.try_exists().map_err(|_| IO)? {
                OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .mode(0o600)
                    .open(&fence)
                    .and_then(|f| f.sync_all())
                    .map_err(|_| IO)?;
                sync_dir(&dir)?;
            }
            return Ok(t.report());
        }
        if op == "rollback" && args == [t.plan.as_str()] && !t.dispatched {
            self.compare_sources(&dir, &t)?;
            if fence.try_exists().map_err(|_| IO)? {
                fs::remove_file(&fence).map_err(|_| IO)?;
                sync_dir(&dir)?;
            }
            t.plan.clear();
            t.items.clear();
            self.store_trial(&t)?;
            return Ok(t.report());
        }
        identity(&fence, false)?;
        self.compare_sources(&dir, &t)?;
        if let ("inspect", [key]) = (op, args) {
            let i = t.items.get(*key).ok_or(HOLD)?;
            if !i.removed || !i.delivery["program"].is_null() {
                return Err(HOLD.into());
            }
            return Ok(json!({"record":i.delivery,"taken":i.taken,"authority":false}));
        }
        if let ("take", [key]) = (op, args) {
            let i = t.items.get_mut(*key).ok_or(HOLD)?;
            let d = &i.delivery;
            if !i.removed
                || i.taken
                || i.kind != "answered"
                || !d["program"].is_null()
                || !d["worker"].is_null()
                || !d["facts"]["operator_reconciliation"].is_null()
                || d["answers"]
                    .as_array()
                    .is_none_or(|a| a.len() != 1 || !a[0]["taken_at"].is_null())
            {
                return Err(HOLD.into());
            }
            let answer = d["answers"][0].clone();
            i.taken = true;
            self.store_trial(&t)?;
            return Ok(answer);
        }
        if args.first() != Some(&t.plan.as_str()) {
            return Err(PLAN.into());
        }
        if op == "resume" && args.len() == 1 && !t.confirmed {
            if digest(
                json!([
                    self.data.owner,
                    self.data.launchers,
                    self.data.producer,
                    t.root,
                    input
                ])
                .to_string(),
            ) != t.plan
            {
                return Err(PLAN.into());
            }
            let manifest = t.validate(input)?;
            t.dispatched = true;
            self.store_trial(&t)?;
            drop(_cards);
            drop(_lock);
            let mut failed = false;
            for row in manifest.rows {
                if let Some(card) = row.card {
                    let item = &t.items[&row.source];
                    if self
                        .data
                        .cards
                        .get(&card.id)
                        .is_some_and(|v| v.last().is_some_and(|b| b.accepted))
                    {
                        continue;
                    }
                    if self
                        .submit(&json!(card).to_string(), item.goal.as_deref(), false)
                        .is_err()
                    {
                        failed = true
                    }
                }
            }
            if failed {
                return Err(HOLD.into());
            }
            return Ok(t.report());
        }
        if !t.dispatched {
            return Err(HOLD.into());
        }
        for item in t.items.values() {
            if let Some(id) = &item.destination
                && self
                    .data
                    .cards
                    .get(id)
                    .and_then(|v| v.first())
                    .is_none_or(|b| {
                        !b.accepted
                            || b.target.as_ref().map(|x| &x.snapshot) != item.snapshot.as_ref()
                    })
            {
                return Err(HOLD.into());
            }
        }
        if matches!(op, "confirm" | "prepare-removal") && args == [&t.plan, &t.audience] {
            t.confirmed = true;
            for item in t.items.values_mut() {
                item.intent = true
            }
            self.store_trial(&t)?;
            if op == "prepare-removal" {
                return Ok(t.report());
            }
            for key in t.items.keys().cloned().collect::<Vec<_>>() {
                if t.items[&key].removed {
                    continue;
                }
                let path = dir.join(&t.items[&key].file);
                self.compare_sources(&dir, &t)?;
                if path.try_exists().map_err(|_| IO)? {
                    fs::remove_file(path).map_err(|_| IO)?;
                }
                sync_dir(&dir)?;
                t.items.get_mut(&key).ok_or(HOLD)?.removed = true;
                self.store_trial(&t)?;
            }
            self.store_trial(&t)?;
        } else if op != "check" || args.len() != 1 || !self.migration_complete() {
            return Err(HOLD.into());
        }
        Ok(t.report())
    }
}

/// Keep the consumer lease through settlement. No I/O to the peer under
/// the queue lock. A reservation does not replace the command's checks.
pub(crate) struct Proof<'a> {
    exchange: Exchange<'a>,
    pub snapshot: String,
    pub reference: String,
    pub revision: String,
    goal: String,
}

impl<'a> Proof<'a> {
    pub fn prepare(
        e: &'a Engine,
        token: &str,
        event: &pefleet_kernel::Event,
    ) -> Result<Self, String> {
        use pefleet_kernel::Event;
        let (goal, scope, choice, commit) = match event {
            Event::Approve {
                goal,
                whole_issue: None,
                without_review: false,
                commit,
                text,
                ..
            } if text.is_empty() => (goal, "approve", "approve", commit),
            Event::Reject {
                goal,
                commit,
                to: None,
                ..
            } => (goal, "reject", "decline", commit),
            _ => return Err(STALE.into()),
        };
        let exchange = Exchange::open(e, None, None)?;
        if !exchange.migration_complete() {
            return Err(HOLD.into());
        }
        let trial = exchange.data.migration.as_ref().ok_or(HOLD)?;
        let item = trial
            .items
            .values()
            .find(|i| i.goal.as_ref() == Some(goal) && i.kind == "review")
            .ok_or(STALE)?;
        let id = item.destination.as_ref().ok_or(HOLD)?;
        let index = exchange
            .data
            .events
            .iter()
            .position(|r| r.card == *id && r.revision == 1)
            .ok_or(STALE)?;
        let receipt = &exchange.data.events[index];
        let snap = digest(json!([receipt.hash, scope]).to_string());
        let expected = digest(json!([snap, token]).to_string());
        if receipt.held
            || receipt.state != State::Reserved
            || receipt.reservation.as_ref() != Some(&expected)
            || !matches!(exchange.recover(index)?.answer,ExternalAnswer::Decision{decision} if decision==choice)
        {
            return Err(STALE.into());
        }
        exchange.current(id, 1)?;
        let queue = e.store.read()?;
        let g = queue.goal(goal).ok_or(STALE)?;
        let tip = crate::facts::hear_branch_tip(&e.settings, g)?;
        if &tip != commit
            || item.delivery["commit"].as_str().unwrap_or_default() != tip
            || item.delivery["files"].as_str().unwrap_or_default()
                != crate::facts::artifacts(&e.settings, g)
        {
            return Err(STALE.into());
        }
        Ok(Self {
            snapshot: item.snapshot.clone().ok_or(HOLD)?,
            reference: receipt.hash.clone(),
            revision: item.delivery["revision"].as_str().ok_or(HOLD)?.into(),
            goal: goal.clone(),
            exchange,
        })
    }

    pub fn verify(&self, q: &pefleet_kernel::Queue) -> Result<(), String> {
        let g = q.goal(&self.goal).ok_or(STALE)?;
        let since = Stop::of(g).and_then(|s| s.since).ok_or(STALE)?;
        let e = self.exchange.e;
        if self.snapshot != digest(json!(g.json()).to_string())
            || q.application(&self.snapshot).is_some()
            || crate::files::has_verdict(&e.settings.verdicts, &self.goal, since).unwrap_or(true)
            || owner(e)? != self.exchange.data.owner
        {
            return Err(STALE.into());
        }
        self.exchange.verify_lease()
    }
}
