//! One dedicated, bounded stream per installation. Rebuild from independently
//! attested facts, retaining only fingerprints and times across retries.
use super::*;
use crate::cards::{self, Cards, Place};
use std::collections::BTreeSet;

const GAP: &str =
    "Incomplete timeline. Restore the original source, registration and application records";
const WRONG: &str = "Timeline authority or recipient changed. Stop and reconcile";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Journal {
    pub(super) recipient: String,
    audience: String,
    rows: Vec<Stamp>,
    acknowledged: usize,
}
#[derive(Serialize, Deserialize)]
struct Stamp {
    source: String,
    recorded: i64,
    body: String,
}
#[derive(Serialize, Deserialize, PartialEq)]
pub(super) struct Proposal {
    header: String,
    source: String,
    pub(super) local: Option<String>,
    displayed: Option<String>,
}
impl Proposal {
    pub(super) fn matches(&self, card: &pefleet_kernel::cards::Card) -> bool {
        self.local.as_ref() == Some(&cards::id(card))
            && self.displayed
                == pefleet_kernel::card_times::clarification::Evidence::read(card)
                    .map(|e| e.revision)
    }
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    generation: String,
    producer: String,
    recipient: String,
    audience: String,
    goal: Option<Label>,
    rows: Vec<Row>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Label {
    incarnation: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    issue: Option<String>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Row {
    id: String,
    seq: usize,
    at: Option<i64>,
    revision: u64,
    fact: Fact,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Replacement {
    supersedes: String,
    previous_decision: String,
    change_summary: String,
}
#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Fact {
    Proposal {
        card: Box<Card>,
        local_card: Option<String>,
        scope: String,
        validity: String,
        purpose: String,
        replacement: Option<Replacement>,
    },
    Question {
        text: String,
    },
    Clarification {
        text: String,
    },
    Defer {
        text: String,
    },
    Wait {
        text: String,
    },
    Retry {
        text: String,
    },
    Answer {
        channel: String,
        recipient: String,
        choice: String,
        reference: Option<String>,
        reason: Option<String>,
    },
    Execution {
        answer: String,
        check: String,
    },
    Verification {
        execution: String,
        evidence: Vec<String>,
        passed: bool,
    },
}

fn hash(v: impl Serialize) -> String {
    digest(json!(v).to_string())
}
fn valid(s: &str) -> bool {
    !s.trim().is_empty() && s.chars().count() <= 2048
}
fn utc(at: i64) -> Result<String, String> {
    if !(0..=253402300799).contains(&at) {
        return Err(GAP.into());
    }
    // SAFETY: the output points to writable storage, read only on success.
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    let t = at as libc::time_t;
    // SAFETY: both arguments live until gmtime_r returns.
    if unsafe { libc::gmtime_r(&t, tm.as_mut_ptr()) }.is_null() {
        return Err(GAP.into());
    }
    // SAFETY: gmtime_r succeeded and initialized tm.
    let t = unsafe { tm.assume_init() };
    Ok(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.000Z",
        t.tm_year + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min,
        t.tm_sec
    ))
}

impl Journal {
    pub(super) fn new((recipient, audience): (&str, &str)) -> Result<Self, String> {
        if !exchange_id(recipient) || !exchange_id(audience) {
            return Err(WRONG.into());
        }
        Ok(Self {
            recipient: recipient.into(),
            audience: audience.into(),
            rows: vec![],
            acknowledged: 0,
        })
    }
}

impl Exchange<'_> {
    fn journal(&self) -> Result<&Journal, String> {
        self.data.timeline.as_ref().ok_or_else(|| GAP.into())
    }
    pub(crate) fn timeline_status(&self) -> Result<Value, String> {
        let j = self.journal()?;
        Ok(
            json!({"acknowledged":j.acknowledged,"outstanding":j.rows.len().checked_sub(j.acknowledged).ok_or(GAP)?,"complete":false}),
        )
    }
    fn source(&self, target: Option<&Target>) -> Result<Source, String> {
        let j = self.journal()?;
        self.check()?;
        let bytes = self.client.facts()?;
        self.check()?;
        let source: Source = serde_json::from_slice(&bytes).map_err(|_| GAP)?;
        if !exchange_id(&source.generation)
            || source.producer != self.data.producer
            || source.recipient != j.recipient
            || source.audience != j.audience
            || source.goal.as_ref().map(|g| &g.incarnation) != target.map(|t| &t.incarnation)
            || source
                .goal
                .as_ref()
                .is_some_and(|g| !valid(&g.name) || g.issue.as_deref().is_some_and(|s| !valid(s)))
        {
            return Err(WRONG.into());
        }
        let mut ids = BTreeSet::new();
        if source.rows.is_empty()
            || source.rows.len() > 100
            || source.rows.len() < j.rows.len()
            || j.acknowledged > j.rows.len()
        {
            return Err(GAP.into());
        }
        for (i, row) in source.rows.iter().enumerate() {
            if row.seq != i + 1
                || !exchange_id(&row.id)
                || !ids.insert(&row.id)
                || row.revision == 0
                || j.rows.get(i).is_some_and(|stamp| stamp.source != hash(row))
            {
                return Err(GAP.into());
            }
        }
        Ok(source)
    }
    fn local_card(&self, t: &Target) -> Result<pefleet_kernel::cards::Card, String> {
        let settings = &self.e.settings;
        let place = Place::of(settings)?;
        let cards = Cards::of(settings.given.as_ref())?;
        let lock = cards.lock(|| true)?;
        let c = lock.same(&place.card(&t.goal, true, 0)).ok_or(STALE)?;
        let q = self.e.store.read()?;
        let goal = q.goal(&t.goal).ok_or(STALE)?;
        if !place.has(&c)
            || c.to.is_some()
            || c.fit(Some(goal), None, None) != pefleet_kernel::cards::Fit::Now
            || hash(goal.json()) != t.snapshot
        {
            return Err(STALE.into());
        }
        Ok(c)
    }
    pub(super) fn prepare(
        &self,
        c: &Card,
        bound: Option<&Target>,
        local: bool,
    ) -> Result<Option<Proposal>, String> {
        if self.data.timeline.is_none() && !local {
            return Ok(None);
        }
        let input = self.source(bound)?;
        let header = hash((&input.generation, &input.goal));
        if c.kind() != "review"
            || self.data.cards.iter().any(|(id, versions)| {
                id != &c.id
                    || versions.iter().any(|b| {
                        b.proposal
                            .as_ref()
                            .is_none_or(|p| p.header != header || p.local.is_some() != local)
                    })
            })
        {
            return Err(GAP.into());
        }
        let row = input
            .rows
            .iter()
            .find(|r| {
                r.revision == c.revision
                    && matches!(&r.fact,Fact::Proposal{card,..} if hash(card)==hash(c))
            })
            .ok_or(GAP)?;
        // Refuse an unusable source before permanently occupying a revision.
        if row.at.is_none_or(|at| at < 0 || at > crate::engine::now())
            || !matches!(&row.fact,Fact::Proposal{scope,validity,purpose,..}
                if exchange_id(scope)&&valid(validity)&&valid(purpose))
        {
            return Err(GAP.into());
        }
        let mut displayed = None;
        let local = if local {
            let t = bound.ok_or(STALE)?;
            let _lock = self.e.lock()?;
            let current = self.local_card(t)?;
            displayed = pefleet_kernel::card_times::clarification::Evidence::read(&current)
                .map(|e| e.revision);
            if current.text.title != json!(c)["title"] || !current.answers.is_empty() {
                return Err(STALE.into());
            }
            Some(cards::id(&current))
        } else {
            None
        };
        if !matches!(&row.fact,Fact::Proposal{local_card,..} if *local_card==local) {
            return Err(STALE.into());
        }
        Ok(Some(Proposal {
            displayed,
            header,
            source: hash(row),
            local,
        }))
    }

    // Read through the end, including replies arriving after the last sync.
    // A match corroborates an attestation. It never creates one.
    fn corroborate(&self) -> Result<(), String> {
        let mut after = None;
        let mut seen = 0;
        loop {
            let (page, next) = self.page(after.as_deref())?;
            if page.is_empty() {
                break;
            }
            for event in page {
                let r = self.data.events.get(seen).ok_or(GAP)?;
                if r.hash != hash(event) || r.held || r.state == State::Stale {
                    return Err(GAP.into());
                }
                seen += 1;
            }
            after = Some(next);
        }
        if seen != self.data.events.len() {
            return Err(GAP.into());
        }
        Ok(())
    }
    fn checked_plan(&self) -> Result<(Vec<Value>, Vec<Stamp>), String> {
        self.journal()?;
        let (id, versions) = self.data.cards.first_key_value().ok_or(GAP)?;
        let latest = versions.last().ok_or(GAP)?;
        if self.data.cards.len() != 1 || !latest.accepted {
            return Err(GAP.into());
        }
        let target = latest.target.as_ref();
        let source = self.source(target)?;
        let local = latest.proposal.as_ref().ok_or(GAP)?.local.as_deref();
        if local.is_none() {
            self.corroborate()?
        }
        {
            let _lock = self.e.lock()?;
            let queue = self.e.store.read()?;
            let applied = target
                .filter(|_| local.is_some() || self.migration_complete())
                .and_then(|t| queue.application(&t.snapshot));
            let current = if applied.is_none() {
                self.current(id, versions.len() as u64)?;
                if local.is_some() {
                    let card = self.local_card(target.ok_or(GAP)?)?;
                    if !latest.proposal.as_ref().ok_or(GAP)?.matches(&card) {
                        return Err(STALE.into());
                    }
                    Some(card)
                } else {
                    None
                }
            } else {
                None
            };
            self.plan(&source, id, versions, current.as_ref(), applied)
        }
    }
    pub(crate) fn publish(&mut self) -> Result<Value, String> {
        let (events, stamps) = self.checked_plan()?;
        self.data.timeline.as_mut().ok_or(GAP)?.rows = stamps;
        self.save()?;
        // Replay the entire small partition to repair a missing remote prefix.
        // A receipt never certifies completeness or a human action.
        for (i, event) in events.iter().enumerate() {
            if self.checked_plan()?.0 != events {
                return Err(GAP.into());
            }
            self.client.append(event.clone())?;
            if self.checked_plan()?.0 != events {
                return Err(GAP.into());
            }
            let j = self.data.timeline.as_mut().ok_or(GAP)?;
            if i >= j.acknowledged {
                j.acknowledged = i + 1;
                self.save()?;
            }
        }
        self.timeline_status()
    }

    fn plan(
        &self,
        source: &Source,
        id: &str,
        versions: &[Binding],
        local: Option<&pefleet_kernel::cards::Card>,
        applied: Option<&Value>,
    ) -> Result<(Vec<Value>, Vec<Stamp>), String> {
        let j = self.journal()?;
        let mut events = Vec::new();
        let mut stamps = Vec::new();
        let mut revision = 0;
        let mut scope = None;
        let mut decision = None;
        let mut executed = None;
        let mut matched = 0;
        let mut previous = None;
        let now = crate::engine::now();
        for (i, row) in source.rows.iter().enumerate() {
            let b = versions.get((row.revision - 1) as usize).ok_or(GAP)?;
            let p = b.proposal.as_ref().ok_or(GAP)?;
            if !b.accepted || p.header != hash((&source.generation, &source.goal)) {
                return Err(GAP.into());
            }
            let mut at = row.at;
            let data = match &row.fact {
                Fact::Proposal {
                    card,
                    local_card: _,
                    scope: s,
                    validity,
                    purpose,
                    replacement,
                } => {
                    if row.revision != revision + 1
                        || p.source != hash(row)
                        || b.hash != hash(card)
                        || card.id != id
                        || card.revision != row.revision
                        || !exchange_id(s)
                        || !valid(validity)
                        || !valid(purpose)
                        || scope.is_some_and(|old| old != s)
                        || replacement
                            .as_ref()
                            .map(|r| (&r.supersedes, &r.previous_decision))
                            != decision.map(|(id, choice, _, _)| (id, choice))
                        || replacement
                            .as_ref()
                            .is_some_and(|r| !valid(&r.change_summary))
                    {
                        return Err(GAP.into());
                    }
                    revision = row.revision;
                    scope = Some(s);
                    let c = json!(card);
                    let intent = &c["intent"];
                    json!({"kind":if revision==1{"proposal"}else{"revision"},"scope":s,"validity":validity,"question":c["title"],
                        "purpose":purpose,"impact":c["context"],"evidence":c["evidence"],"uncertainty":c["risk"],
                        "aiRecommendation":intent["recommendation"],"replacement":replacement,
                        "options":[{"choice":"approve","tradeoff":intent["approve"]},{"choice":"decline","tradeoff":intent["decline"]}]})
                }
                _ if row.revision != revision => return Err(GAP.into()),
                Fact::Answer {
                    channel,
                    recipient,
                    choice,
                    reference,
                    reason,
                } => {
                    if recipient != &source.recipient
                        || !matches!(choice.as_str(), "approve" | "decline")
                        || decision.is_some_and(|(_, _, rev, _)| rev == revision)
                        || reason.as_deref().is_some_and(|r| !valid(r))
                    {
                        return Err(WRONG.into());
                    }
                    match channel.as_str() {
                        "inbox" if p.local.is_none() => {
                            let r = self
                                .data
                                .events
                                .iter()
                                .find(|r| r.card == id && r.revision == revision)
                                .ok_or(GAP)?;
                            let expected = json!({"v":1,"type":"answered","producer":source.producer,"cardId":id,"revision":revision,
                                "eventId":r.id,"sequence":matched+1,"answer":{"decision":choice}});
                            if reference.as_ref() != Some(&r.id) || hash(expected) != r.hash {
                                return Err(GAP.into());
                            }
                            matched += 1;
                        }
                        "inbox" => {
                            let key = reference.as_deref().filter(|r| !r.is_empty()).ok_or(GAP)?;
                            if revision == versions.len() as u64 && applied.is_none() {
                                let card = local.ok_or(GAP)?;
                                if cards::answer_ref(card, &self.e.settings).as_deref() != Some(key)
                                    || card
                                        .answers
                                        .last()
                                        .is_none_or(|a| a.text != *choice || Some(a.at) != at)
                                {
                                    return Err(GAP.into());
                                }
                            } else if i >= j.rows.len()
                                && (applied.is_none() || revision != versions.len() as u64)
                            {
                                return Err(GAP.into());
                            }
                        }
                        "chat" if reference.is_none() => {}
                        _ => return Err(WRONG.into()),
                    }
                    decision = Some((&row.id, choice, revision, reference.as_deref()));
                    let mut answer = json!({"kind":"answer","decisionId":row.id,"channel":channel,"actorRole":"human","choice":choice});
                    if let Some(reason) = reason {
                        answer["humanReason"] = json!(reason)
                    }
                    answer
                }
                Fact::Execution { answer, check } => {
                    let receipt = applied.ok_or(GAP)?;
                    let (key, choice, rev, reference) = decision.ok_or(GAP)?;
                    let reference = reference.ok_or(GAP)?;
                    let answered = source.rows[..i]
                        .iter()
                        .find(|r| r.id == *key)
                        .and_then(|r| r.at)
                        .ok_or(GAP)?;
                    let matches = if p.local.is_none() && self.migration_complete() {
                        self.data.events.iter().any(|r| {
                            r.id == reference
                                && r.card == id
                                && r.revision == revision
                                && r.state == State::Applied
                                && receipt["reference"] == r.hash
                        }) && matches!(
                            (receipt["action"].as_str(), choice.as_str()),
                            (Some("approved"), "approve") | (Some("rejected"), "decline")
                        )
                    } else if !receipt["saved"].is_null() {
                        receipt["reference"] == reference
                            && p.displayed.is_some()
                            && receipt["card"] == json!(p.displayed)
                            && receipt["saved"] == answered
                            && matches!(
                                (receipt["action"].as_str(), choice.as_str()),
                                (Some("approved"), "approve") | (Some("rejected"), "decline")
                            )
                    } else {
                        receipt["card"] == json!(p.local)
                            && receipt["reference"] == hash((reference, answered, choice))
                    };
                    if executed.is_some()
                        || at.is_some()
                        || rev != revision
                        || key != answer
                        || !valid(check)
                        || !matches
                    {
                        return Err(GAP.into());
                    }
                    at = receipt["at"].as_i64();
                    executed = Some(&row.id);
                    let action = receipt["action"].as_str().ok_or(GAP)?;
                    let state = receipt["state"].as_str().ok_or(GAP)?;
                    json!({"kind":"execution","decisionId":key,"result":format!("{action} ({state})"),"check":check})
                }
                Fact::Verification {
                    execution,
                    evidence,
                    passed,
                } => {
                    let (key, _, rev, _) = decision.ok_or(GAP)?;
                    if rev != revision
                        || executed != Some(execution)
                        || evidence.is_empty()
                        || !evidence.iter().all(|v| valid(v))
                    {
                        return Err(GAP.into());
                    }
                    json!({"kind":"verification","decisionId":key,"evidence":evidence,"passed":passed})
                }
                Fact::Question { text }
                | Fact::Clarification { text }
                | Fact::Defer { text }
                | Fact::Wait { text }
                | Fact::Retry { text } => {
                    if !valid(text) {
                        return Err(GAP.into());
                    }
                    json!(row.fact)
                }
            };
            let recorded = j.rows.get(i).map_or(now, |s| s.recorded);
            let at = at.ok_or(GAP)?;
            if at > recorded
                || previous.is_some_and(|t| {
                    t > at || t == at && !matches!(row.fact, Fact::Execution { .. })
                })
            {
                return Err(GAP.into());
            }
            previous = Some(at);
            let event = json!({"v":2,"producer":source.producer,"goal":source.goal,"audience":source.audience,"eventId":row.id,
                "cardId":id,"revision":revision,"occurredAt":utc(at)?,"recordedAt":utc(recorded)?,"data":data});
            let body = hash(&event);
            if j.rows.get(i).is_some_and(|s| s.body != body) {
                return Err(GAP.into());
            }
            events.push(event);
            stamps.push(Stamp {
                source: hash(row),
                recorded,
                body,
            });
        }
        if revision != versions.len() as u64
            || local.is_some_and(|card| {
                !card.answers.is_empty()
                    && decision
                        .is_none_or(|(_, _, rev, reference)| rev != revision || reference.is_none())
            })
            || matched != self.data.events.len()
            || executed.is_some() != applied.is_some()
        {
            return Err(GAP.into());
        }
        Ok((events, stamps))
    }
}
