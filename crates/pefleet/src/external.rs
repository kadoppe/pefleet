//! One private subscriber per producer. The lease never blocks the queue.
//! The sandbox migration also preserves pre-existing delivery evidence.
mod migration;
pub(crate) use migration::Proof;
mod timeline;
use crate::{
    drivers::{
        AnswerEvent as Event, CardExchange, ExternalAnswer, Submission as Card, exchange_id,
    },
    engine::Engine,
    flock,
    monitor::wake::{self, digest},
};
use pefleet_kernel::Status;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

const LOST: &str = "Cannot verify the private exchange. Restore the original connection and ledger";
const STALE: &str = "Stale or uncertain card. Reconcile the original stop and revision";
const HISTORY: &str = "Inconsistent answer history. Stop and reconcile before continuing";
const FILE: &str = "ledger.json";

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Ledger {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    migration: Option<migration::Trial>,
    producer: String,
    owner: String,
    launchers: String,
    drain: bool,
    cards: BTreeMap<String, Vec<Binding>>,
    events: Vec<Receipt>,
    position: usize,
    after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    timeline: Option<timeline::Journal>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    ledger: Ledger,
    checksum: String,
}
#[derive(Serialize, Deserialize, PartialEq)]
struct Target {
    goal: String,
    incarnation: String,
    snapshot: String,
}
#[derive(Serialize, Deserialize)]
struct Binding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proposal: Option<timeline::Proposal>,
    target: Option<Target>,
    kind: String,
    hash: String,
    accepted: bool,
}
#[derive(Serialize, Deserialize)]
struct Receipt {
    id: String,
    hash: String,
    card: String,
    revision: u64,
    state: State,
    held: bool,
    reservation: Option<String>,
    chat: BTreeMap<String, String>,
}
#[derive(Serialize, Deserialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum State {
    Pending,
    Reading,
    Taken,
    Stale,
    Reserved,
    Applied,
}

pub struct Exchange<'a> {
    e: &'a Engine,
    dir: PathBuf,
    client: Box<dyn CardExchange>,
    lease: File,
    data: Ledger,
}
fn private(path: &Path, dir: bool) -> Result<fs::Metadata, String> {
    let m = path.symlink_metadata().map_err(|_| LOST)?;
    // SAFETY: geteuid takes no arguments and has no preconditions.
    if m.uid() != unsafe { libc::geteuid() }
        || if dir {
            !m.is_dir() || m.mode() & 0o077 != 0
        } else {
            !m.is_file() || m.mode() & 0o022 != 0
        }
    {
        return Err(LOST.into());
    }
    Ok(m)
}
fn launchers(dir: &Path, timeline: bool) -> Result<String, String> {
    let mut hashes = Vec::new();
    for op in ["register", "subscribe"]
        .into_iter()
        .chain(["facts", "seal", "append"].into_iter().filter(|_| timeline))
    {
        let path = dir.join(op);
        if private(&path, false)?.len() > 1024 * 1024 {
            return Err(LOST.into());
        }
        hashes.push(digest(fs::read(path).map_err(|_| LOST)?));
    }
    Ok(digest(hashes.join("/")))
}
fn owner(e: &Engine) -> Result<String, String> {
    e.store.read()?.check_usable().map_err(|_| LOST)?;
    let sessions = e.askers();
    let [one] = sessions.as_slice() else {
        return Err("Use the original operator session".into());
    };
    let home = &e.settings.home;
    let m = home.metadata().map_err(|_| LOST)?;
    let epoch = wake::recovery::guard(e)?;
    Ok(digest(format!(
        "{home:?} {} {} {one:?} {epoch:?}",
        m.dev(),
        m.ino()
    )))
}
fn target(e: &Engine, name: Option<&str>) -> Result<Option<Target>, String> {
    let Some(name) = name else { return Ok(None) };
    let queue = e.store.read()?;
    queue.check_usable().map_err(|_| LOST)?;
    let goal = queue.goal(name).ok_or(STALE)?;
    if !matches!(goal.status(), Status::Park { .. } | Status::Gate { .. }) {
        return Err(STALE.into());
    }
    let incarnation = format!("g{}", goal.text("wait_id").ok_or(STALE)?);
    if !exchange_id(&incarnation) {
        return Err(STALE.into());
    }
    Ok(Some(Target {
        goal: name.into(),
        incarnation,
        snapshot: digest(json!(goal.json()).to_string()),
    }))
}

impl<'a> Exchange<'a> {
    pub fn open(
        e: &'a Engine,
        init: Option<&str>,
        timeline: Option<(&str, &str)>,
    ) -> Result<Self, String> {
        let (dir, client) = e.settings.exchange()?;
        private(&dir, true)?;
        let lease = flock::reader(&dir.join("consumer.lock"), true)
            .map_err(|_| "Exchange busy or inaccessible")?;
        let path = dir.join(FILE);
        let who = {
            let _lock = e.lock()?;
            owner(e)?
        };
        let data = if let Some(producer) = init {
            if !exchange_id(producer) || path.try_exists().map_err(|_| LOST)? {
                return Err(LOST.into());
            }
            let timeline = timeline.map(timeline::Journal::new).transpose()?;
            let hashes = launchers(&dir, timeline.is_some())?;
            // A lost ledger must never turn into a fresh subscription.
            let mut marker = OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(dir.join("bound"))
                .map_err(|_| LOST)?;
            if timeline.is_some() {
                marker
                    .write_all(b"v2")
                    .and_then(|_| marker.sync_all())
                    .map_err(|_| LOST)?;
            }
            Ledger {
                timeline,
                producer: producer.into(),
                owner: who,
                launchers: hashes,
                ..Ledger::default()
            }
        } else {
            private(&dir.join("bound"), false)?;
            private(&path, false)?;
            let Saved { ledger, checksum } =
                serde_json::from_slice(&fs::read(path).map_err(|_| LOST)?).map_err(|_| LOST)?;
            if digest(serde_json::to_vec(&ledger).map_err(|_| LOST)?) != checksum
                || fs::read(dir.join("bound")).map_err(|_| LOST)?
                    != if ledger.timeline.is_some() {
                        b"v2".as_slice()
                    } else {
                        b""
                    }
                || who != ledger.owner
                || ledger.position > ledger.events.len()
                || !exchange_id(&ledger.producer)
            {
                return Err(LOST.into());
            }
            ledger
        };
        let mut this = Self {
            e,
            dir,
            lease,
            client: Box::new(client),
            data,
        };
        if init.is_some() {
            this.save()?
        }
        this.verify_fence()?;
        if this.migration_complete() {
            let queue = e.store.read()?;
            for r in &mut this.data.events {
                if r.state == State::Reserved
                    && let Some(binding) = this
                        .data
                        .cards
                        .get(&r.card)
                        .and_then(|v| v.first())
                        .and_then(|b| b.target.as_ref())
                    && queue
                        .application(&binding.snapshot)
                        .is_some_and(|a| a["reference"] == r.hash)
                {
                    r.state = State::Applied;
                }
            }
        }
        Ok(this)
    }
    fn verify_lease(&self) -> Result<(), String> {
        private(&self.dir, true)?;
        let m = private(&self.dir.join("consumer.lock"), false)?;
        let held = self.lease.metadata().map_err(|_| LOST)?;
        if (m.dev(), m.ino()) != (held.dev(), held.ino()) || self.e.has_lost_its_home() {
            return Err(LOST.into());
        }
        Ok(())
    }
    fn save(&self) -> Result<(), String> {
        self.verify_lease()?;
        let tmp = self.dir.join(wake::id()?);
        let mut out = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|_| LOST)?;
        let checksum = digest(serde_json::to_vec(&self.data).map_err(|_| LOST)?);
        let bytes = serde_json::to_vec(&json!({"ledger":self.data,"checksum":checksum}))
            .map_err(|_| LOST)?;
        out.write_all(&bytes)
            .and_then(|()| out.sync_all())
            .and_then(|()| fs::rename(&tmp, self.dir.join(FILE)))
            .and_then(|()| File::open(&self.dir)?.sync_all())
            .map_err(|_| LOST.into())
    }
    fn check(&self) -> Result<(), String> {
        self.verify_lease()?;
        if launchers(&self.dir, self.data.timeline.is_some())? != self.data.launchers
            || self.e.is_over()
        {
            return Err(LOST.into());
        }
        let _lock = self.e.lock()?;
        if owner(self.e)? != self.data.owner {
            return Err(LOST.into());
        }
        Ok(())
    }
    pub fn drain(&mut self) -> Result<(), String> {
        if self.data.migration.is_some() && !self.migration_complete() {
            return Err("Finish the migration before draining".into());
        }
        self.data.drain = true;
        self.save()
    }
    pub fn status(&self) -> Value {
        let mut list = Vec::new();
        for (id, versions) in &self.data.cards {
            for (i, b) in versions.iter().enumerate() {
                let event = self
                    .data
                    .events
                    .iter()
                    .find(|e| e.card == *id && e.revision == i as u64 + 1);
                list.push(json!({"cardId":id,"revision":i+1,"goalId":b.target.as_ref().map(|t|&t.incarnation),
                "current":if versions.last().is_some_and(|b|b.accepted){Some(i+1==versions.len())}else{None},
                "registered":b.accepted,"kind":b.kind,"state":event.map(|r|r.state),
                "conflict":event.filter(|r|r.held).map(|_|"held")}));
            }
        }
        let local = self
            .data
            .cards
            .values()
            .flatten()
            .any(|b| b.proposal.as_ref().is_some_and(|p| p.local.is_some()));
        json!({"producer":self.data.producer,"draining":self.data.drain,"cards":list,"answerIn":if local{"pefleet"}else{"pehq"}})
    }
    pub fn register(
        &mut self,
        input: &str,
        goal: Option<&str>,
        local: bool,
    ) -> Result<Value, String> {
        if self.data.migration.is_some() && !self.migration_complete() {
            return Err("Finish the migration first".into());
        }
        self.submit(input, goal, local)
    }
    fn submit(&mut self, input: &str, goal: Option<&str>, local: bool) -> Result<Value, String> {
        let c = Card::parse(input)?;
        let existing = self.data.cards.get(&c.id);
        let retry = existing
            .is_some_and(|v| v.len() as u64 == c.revision && v.last().is_some_and(|b| !b.accepted));
        if self.data.drain && !retry {
            return Err("Registration stopped. Continue collection only".into());
        }
        // A pending reply could already be in the stream before this edit.
        if !local
            && c.revision > 1
            && existing.is_some_and(|v| v.len() as u64 + 1 == c.revision)
            && self.sync()?["received"] != 0
        {
            return Err("New replies arrived. Check the inbox before revising".into());
        }
        self.check()?;
        let bound = {
            let _lock = self.e.lock()?;
            target(self.e, goal)?
        };
        if self.migration_complete()
            && self
                .data
                .migration
                .as_ref()
                .is_some_and(|m| m.protects(&c.id, bound.as_ref()))
        {
            return Err("A migration already owns this ID or stop".into());
        }
        let hash = digest(json!(c).to_string());
        let proposal = self.prepare(&c, bound.as_ref(), local)?;
        let versions = self.data.cards.entry(c.id.clone()).or_default();
        let n = versions.len() as u64;
        if c.revision == n + 1 {
            if versions
                .last()
                .is_some_and(|b| !b.accepted || b.target != bound || b.kind != c.kind())
                || self
                    .data
                    .events
                    .iter()
                    .any(|r| r.card == c.id && (r.held || !matches!(r.state, State::Applied)))
            {
                return Err(STALE.into());
            }
            versions.push(Binding {
                proposal,
                target: bound,
                hash,
                kind: c.kind().into(),
                accepted: local,
            });
            if !local {
                self.save()?;
            }
        } else if n != c.revision
            || versions
                .last()
                .is_none_or(|b| b.hash != hash || b.target != bound || b.proposal != proposal)
        {
            return Err(STALE.into());
        }
        let result = if local {
            let _lock = self.e.lock()?;
            let b = self.data.cards[&c.id].last().ok_or(STALE)?;
            let bound = b.target.as_ref().ok_or(STALE)?;
            if target(self.e, goal)?.as_ref() != Some(bound) {
                return Err(STALE.into());
            }
            let place = crate::cards::Place::of(&self.e.settings)?;
            let cards = crate::cards::Cards::of(self.e.settings.given.as_ref())?;
            let held = cards.lock(|| true)?;
            let current = held.same(&place.card(&bound.goal, true, 0)).ok_or(STALE)?;
            if !current.answers.is_empty()
                || !b.proposal.as_ref().is_some_and(|p| p.matches(&current))
            {
                return Err(STALE.into());
            }
            let path = self.dir.join(format!("watch-{}", bound.snapshot));
            if !path.try_exists().map_err(|_| LOST)? {
                OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .mode(0o600)
                    .open(&path)
                    .and_then(|f| f.sync_all())
                    .map_err(|_| LOST)?;
            }
            private(&path, false)?;
            // Publish the local binding in a single ledger replacement while
            // the stop and card are locked. No pending registration to resume.
            self.save()?;
            return Ok(
                json!({"status":"bound","cardId":c.id,"revision":c.revision,"goalId":bound.incarnation}),
            );
        } else {
            self.client.register(&self.data.producer, &c)
        };
        self.check()?;
        let versions = self.data.cards.get_mut(&c.id).ok_or(STALE)?;
        let b = versions.last_mut().ok_or(STALE)?;
        let status = match result? {
            crate::drivers::Registration::Stored(status) => status,
            crate::drivers::Registration::Returned(why) => {
                if !b.accepted {
                    if self
                        .data
                        .events
                        .iter()
                        .any(|r| r.card == c.id && r.revision == c.revision)
                    {
                        return Err(HISTORY.into());
                    }
                    versions.pop();
                    if versions.is_empty() && self.data.timeline.is_some() {
                        self.data.cards.remove(&c.id);
                    }
                    self.save()?;
                }
                return Err(why);
            }
        };
        b.accepted = true;
        for old in &mut self.data.events {
            if old.card == c.id && old.revision < c.revision && old.state == State::Pending {
                old.state = State::Stale;
            }
        }
        let result = json!({"status":status,"cardId":c.id,"revision":c.revision,"goalId":b.target.as_ref().map(|t|&t.incarnation)});
        self.save()?;
        let _lock = self.e.lock()?;
        self.current(&c.id, c.revision)?;
        Ok(result)
    }
    fn current(&self, id: &str, rev: u64) -> Result<(), String> {
        if !self.matches_stop(id, rev)? {
            return Err(STALE.into());
        }
        if !self.data.cards[id].last().is_some_and(|b| b.accepted) {
            return Err("Confirm the uncertain registration before collecting the reply".into());
        }
        Ok(())
    }
    // Until an uncertain edit is settled, neither revision may be delivered.
    // Keep the prior reply pending in case the server rejects the edit.
    fn matches_stop(&self, id: &str, rev: u64) -> Result<bool, String> {
        let versions = self.data.cards.get(id).ok_or(STALE)?;
        let b = versions.get((rev - 1) as usize).ok_or(HISTORY)?;
        if versions
            .iter()
            .skip(rev as usize)
            .any(|later| later.accepted)
        {
            return Ok(false);
        }
        match target(self.e, b.target.as_ref().map(|t| t.goal.as_str())) {
            Ok(now) => Ok(b.target == now),
            Err(reason) if reason == STALE => Ok(false),
            Err(reason) => Err(reason),
        }
    }
    fn page(&self, after: Option<&str>) -> Result<(Vec<Event>, String), String> {
        self.check()?;
        let result = self.client.subscribe(&self.data.producer, after);
        self.check()?;
        result
    }
    pub fn sync(&mut self) -> Result<Value, String> {
        let mut restarted = false;
        loop {
            let (events, next) = match self.page(self.data.after.as_deref()) {
                Err(s) if s == "cursor_expired" && !restarted && self.data.after.is_some() => {
                    self.data.position = 0;
                    self.data.after = None;
                    self.save()?;
                    restarted = true;
                    continue;
                }
                other => other?,
            };
            let len = events.len();
            if len == 0 && self.data.position < self.data.events.len() {
                return Err(HISTORY.into());
            }
            let _lock = self.e.lock()?;
            for e in events {
                if e.sequence != self.data.position as u64 + 1 {
                    return Err(HISTORY.into());
                }
                let hash = digest(json!(e).to_string());
                if let Some(old) = self.data.events.get(self.data.position) {
                    if old.hash != hash {
                        return Err(HISTORY.into());
                    }
                } else {
                    let versions = self.data.cards.get(&e.card_id).ok_or(HISTORY)?;
                    let b = versions.get((e.revision - 1) as usize).ok_or(HISTORY)?;
                    if b.proposal.as_ref().is_some_and(|p| p.local.is_some())
                        || b.kind != e.answer.kind()
                        || self.data.events.iter().any(|r| {
                            r.id == e.event_id || r.card == e.card_id && r.revision == e.revision
                        })
                    {
                        return Err(HISTORY.into());
                    }
                    let state = if self.matches_stop(&e.card_id, e.revision)? {
                        State::Pending
                    } else {
                        State::Stale
                    };
                    self.data.events.push(Receipt {
                        id: e.event_id,
                        hash,
                        card: e.card_id,
                        revision: e.revision,
                        state,
                        held: false,
                        reservation: None,
                        chat: BTreeMap::new(),
                    });
                }
                self.data.position += 1;
            }
            self.data.after = Some(next);
            self.save()?;
            return Ok(json!({"received":len,"position":self.data.position,"inbox":self.status()}));
        }
    }
    // Re-read from the start without changing the intake cursor. Verify earlier
    // pages too: a cursor is not a durable answer or an access grant.
    fn recover(&self, index: usize) -> Result<Event, String> {
        let mut after = None;
        let mut pos = 0;
        let mut found = None;
        while pos < self.data.events.len() {
            let (page, next) = self.page(after.as_deref())?;
            if page.is_empty() {
                return Err(HISTORY.into());
            }
            for e in page {
                if pos == self.data.events.len() {
                    return Err("New replies arrived. Sync before reading".into());
                }
                if self
                    .data
                    .events
                    .get(pos)
                    .is_none_or(|r| r.hash != digest(json!(e).to_string()))
                {
                    return Err(HISTORY.into());
                }
                if index == pos {
                    found = Some(e);
                }
                pos += 1;
            }
            after = Some(next);
        }
        found.ok_or(HISTORY.into())
    }
    fn locate(&mut self, id: &str, rev: u64) -> Result<usize, String> {
        if self.data.migration.is_some() && !self.migration_complete() {
            return Err("Confirm the migration before delivery".into());
        }
        let index = self
            .data
            .events
            .iter()
            .position(|r| r.card == id && r.revision == rev)
            .ok_or("No collected event. Sync first")?;
        if let Err(reason) = self.current(id, rev) {
            if reason != STALE {
                return Err(reason);
            }
            let r = &mut self.data.events[index];
            if r.state == State::Pending {
                r.state = State::Stale;
                self.save()?
            }
            return Err(STALE.into());
        }
        Ok(index)
    }
    pub fn take(
        &mut self,
        id: &str,
        rev: u64,
        again: bool,
        mut out: impl Write,
    ) -> Result<(), String> {
        let index = self.locate(id, rev)?;
        let state = self.data.events[index].state;
        if !matches!(
            (state, again),
            (State::Pending, false) | (State::Reading | State::Taken, true)
        ) {
            return Err("Check delivery status and reconcile any prior read".into());
        }
        let e = self.recover(index)?;
        {
            let _lock = self.e.lock()?;
            self.locate(id, rev)?;
            if owner(self.e)? != self.data.owner {
                return Err(LOST.into());
            }
            self.data.events[index].state = State::Reading;
            self.save()?;
        }
        if self.data.events[index].held {
            crate::engine::complain("Chat conflict held. Reconcile before acting");
        }
        writeln!(out, "{}", json!(e))
            .and_then(|()| out.flush())
            .map_err(|_| "Check prior delivery before reading again")?;
        self.data.events[index].state = State::Taken;
        self.save()
    }
    /// One response per immutable answer. A reservation is only an interruption
    /// guard. It cannot authorize execution or settle a gate.
    pub fn reconcile(&mut self, id: &str, rev: u64, input: &str) -> Result<Value, String> {
        use pefleet_kernel::cards::reconcile::{Decision, decide};
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Request {
            scope: Option<String>,
            snapshot: Option<String>,
            message: Option<String>,
            choice: Option<String>,
            complete: Option<String>,
        }
        let req: Request = serde_json::from_str(input).map_err(|_| "Invalid comparison")?;
        if req.choice.is_some() != req.message.is_some()
            || req.complete.is_some() && req.choice.is_some()
            || [&req.scope, &req.message, &req.choice]
                .into_iter()
                .flatten()
                .any(|s| s.trim().is_empty())
        {
            return Err(STALE.into());
        }
        let index = self.locate(id, rev)?;
        let event = self.recover(index)?;
        let _lock = self.e.lock()?;
        self.locate(id, rev)?;
        if owner(self.e)? != self.data.owner {
            return Err(LOST.into());
        }
        let receipt = &mut self.data.events[index];
        let snapshot = digest(json!([receipt.hash, req.scope]).to_string());
        if req.snapshot.as_ref().is_some_and(|s| s != &snapshot)
            || req.snapshot.is_some() && req.scope.is_none()
        {
            return Err(STALE.into());
        }
        let answer = match event.answer {
            ExternalAnswer::Text { text } => text,
            ExternalAnswer::Decision { decision } => decision,
        };
        if let (Some(message), Some(choice)) = (req.message, req.choice) {
            let message = digest(message);
            let choice = digest(choice);
            if receipt.chat.get(&message).is_some_and(|s| s != &choice)
                || matches!(
                    decide(None, Some(&digest(answer)), Some(&choice), None, &[]),
                    Decision::Hold
                )
            {
                receipt.held = true;
            }
            receipt.chat.insert(message, choice);
        }
        let mut result = json!({"state":receipt.state,"snapshot":snapshot});
        if receipt.held {
            result["prior"] = json!(receipt.state);
            result["state"] = json!("held");
        } else if let Some(token) = req.complete {
            if self
                .data
                .migration
                .as_ref()
                .is_some_and(|m| m.transferred_review(id))
            {
                return Err("Only a queue result can complete a migrated review".into());
            }
            if req.snapshot.is_none()
                || receipt.state != State::Reserved
                || receipt.reservation.as_deref()
                    != Some(&digest(json!([snapshot, token]).to_string()))
            {
                return Err(STALE.into());
            }
            receipt.state = State::Applied;
            result["state"] = json!("applied");
        } else if receipt.state == State::Reserved {
            result["state"] = json!("check");
        } else if req.snapshot.is_some() && receipt.state == State::Taken {
            let token = wake::id()?;
            receipt.reservation = Some(digest(json!([snapshot, token]).to_string()));
            receipt.state = State::Reserved;
            result["state"] = json!("reserved");
            result["reservation"] = json!(token);
        }
        self.save()?;
        Ok(result)
    }
}
