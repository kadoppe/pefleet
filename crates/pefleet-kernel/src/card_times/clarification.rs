//! Observations are evidence about wording only. They cannot answer a card.
use super::Record;
use crate::cards::{Card, Kind};
use crate::insights::Period;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub const KEY: &str = "clarification_v1";
pub const REASONS: [&str; 7] = [
    "background",
    "term",
    "actor",
    "scope",
    "choices",
    "tradeoff",
    "next_action",
];

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub root: String,
    pub instance: String,
    pub revision: String,
    pub generation: usize,
    pub first: i64,
    pub language: u8,
    pub worker: bool,
    pub mask: Option<u8>,
    pub mixed: bool,
    pub gaps: [u8; 2],
    pub incomplete: bool,
    pub decided: bool,
    pub questions: usize,
    pub replies: Vec<usize>,
    pub assessments: BTreeMap<String, u16>,
}

const DECISION: u16 = 1 << 7;
const UNKNOWN: u16 = 1 << 8;
const GAPS: u16 = 127;
pub fn labels(words: &[&str]) -> Option<u16> {
    let mut bits = 0;
    for word in words {
        bits |= match *word {
            "decision" => DECISION,
            "unknown" => UNKNOWN,
            "review" => 512,
            "disagreement" => 1024,
            "new_request" => 2048,
            "unrelated" => 4096,
            "absent" | "misleading" | "supplied" | "corrected" => 0,
            other => {
                1 << REASONS
                    .iter()
                    .position(|r| *r == other.strip_prefix("gap-").unwrap_or(""))?
            }
        };
    }
    let sufficient = (words.contains(&"absent") || words.contains(&"misleading"))
        && (words.contains(&"supplied") || words.contains(&"corrected"));
    (bits != 0 && (bits & GAPS == 0 || sufficient) && (bits & UNKNOWN == 0 || bits == UNKNOWN))
        .then_some(bits)
}

impl Evidence {
    pub fn read(card: &Card) -> Option<Self> {
        let e: Self = serde_json::from_value(card.rest.get(KEY)?.clone()).ok()?;
        let valid = |s: &String| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit());
        (valid(&e.root)
            && valid(&e.revision)
            && e.instance.len() == 16
            && e.instance.bytes().all(|b| b.is_ascii_hexdigit())
            && e.assessments.len() <= 32
            && e.replies.len() <= 32
            && e.replies.iter().all(|i| *i < 32)
            && e.language <= 2
            && e.mask.is_none_or(|m| m <= 127)
            && e.worker == card.worker.is_some()
            && card.to.is_none())
        .then_some(e)
    }
    pub fn save(&self, card: &mut Card) {
        card.rest.insert(KEY.into(), json!(self));
    }
    pub fn answer(&self, card: &Card, i: usize) -> String {
        format!("{}-a{}-{}", self.revision, i, card.answers[i].at)
    }
    pub fn reply(&self, i: usize) -> String {
        format!("{}-q{i}", self.revision)
    }
    pub fn assess(&mut self, handle: &str, bits: u16) -> bool {
        if self.assessments.len() >= 32 && !self.assessments.contains_key(handle) {
            return false;
        }
        let prev = self.assessments.entry(handle.into()).or_default();
        if *prev == UNKNOWN {
            *prev = 0;
        }
        if bits != UNKNOWN || *prev == 0 {
            *prev |= bits;
        }
        self.gaps[usize::from(self.worker)] |= (bits & GAPS) as u8;
        true
    }
    pub fn missing(&self, card: &Card) -> bool {
        let unknown = |key: &str| self.assessments.get(key).is_none_or(|v| *v == UNKNOWN);
        self.incomplete
            || self.questions != self.replies.len()
            || self.replies.iter().any(|i| unknown(&self.reply(*i)))
            || self.assessments.get(&self.revision) == Some(&UNKNOWN)
            || card
                .answers
                .iter()
                .enumerate()
                .any(|(i, a)| match a.answer {
                    Kind::Text => unknown(&self.answer(card, i)),
                    Kind::Other(_) => true,
                    _ => false,
                })
    }
    fn final_choice(&self, card: &Card, closed: bool) -> bool {
        self.decided
            || (closed
                && (self
                    .assessments
                    .get(&self.revision)
                    .is_some_and(|v| v & DECISION != 0)
                    || match card.answers.last() {
                        Some(a) => match a.answer {
                            Kind::Yes | Kind::No | Kind::Option => true,
                            Kind::Text => self
                                .assessments
                                .get(&self.answer(card, card.answers.len() - 1))
                                .is_some_and(|v| v & DECISION != 0),
                            Kind::Other(_) => false,
                        },
                        None => false,
                    }))
    }
}

#[derive(Default, Serialize)]
struct Counts {
    assessed: usize,
    positive: usize,
    same_reason: usize,
    unknown: usize,
}

#[derive(Default, Serialize)]
struct Pair {
    before: Counts,
    after: Counts,
    first_used: Option<i64>,
    last_base: Option<i64>,
}

pub fn report(record: &Record, period: Period, now: i64, history_ok: bool) -> Value {
    let mut roots = BTreeMap::new();
    let mut ambiguous = BTreeSet::new();
    let (mut unknown, mut partial, mut open, mut excluded, mut mixed, mut positive, mut assessed) =
        (0, 0, 0, 0, 0, 0, 0);
    let mut reasons = BTreeMap::new();
    let mut findings = BTreeMap::new();
    let mut coverage = BTreeMap::new();
    let mut open_positive = 0;
    let mut finalized = 0;
    let mut pairs = BTreeMap::<_, Pair>::new();
    let in_period = |at| (period.from..period.to).contains(&at);
    for kept in &record.cards {
        let card = &kept.card;
        if card.to.is_some() {
            excluded += usize::from(in_period(card.asked_at));
            continue;
        }
        let Some(e) = Evidence::read(card) else {
            unknown += usize::from(in_period(card.asked_at));
            *coverage.entry("missing_record").or_insert(0usize) +=
                usize::from(in_period(card.asked_at));
            continue;
        };
        if e.first < now - 30 * 86400 {
            unknown += usize::from(in_period(e.first));
            *coverage.entry("expired").or_insert(0usize) += usize::from(in_period(e.first));
            continue;
        }
        let row = roots
            .entry(e.root.clone())
            .or_insert_with(|| (e.clone(), kept));
        if row.0.generation == e.generation && row.0.revision != e.revision {
            ambiguous.insert(e.root.clone());
        }
        if row.0.generation < e.generation {
            *row = (e, kept);
        }
    }
    for (id, (e, kept)) in roots {
        if ambiguous.contains(&id) {
            unknown += usize::from(in_period(e.first));
            *coverage.entry("ambiguous").or_insert(0usize) += usize::from(in_period(e.first));
            continue;
        }
        for (role, mask) in ["operator", "worker"].into_iter().zip(e.gaps) {
            for (i, r) in REASONS.iter().enumerate() {
                if mask & (1 << i) != 0 {
                    *findings.entry(format!("{role}-{r}")).or_insert(0usize) += 1;
                }
            }
        }
        if !in_period(e.first) {
            continue;
        }
        let card = &kept.card;
        let gaps = e.gaps[0] | e.gaps[1];
        let missing = e.missing(card);
        let done = e.final_choice(card, kept.closed_at.is_some());
        finalized += usize::from(done);
        if !done && kept.closed_at.is_none() {
            open += 1;
            open_positive += usize::from(gaps != 0);
        }
        if missing || (!done && kept.closed_at.is_some()) {
            unknown += 1;
            *coverage
                .entry(if missing {
                    "unassessed_turn"
                } else {
                    "no_choice"
                })
                .or_insert(0usize) += 1;
        }
        if done && (gaps != 0 || !missing) {
            assessed += 1;
            positive += usize::from(gaps != 0);
            partial += usize::from(missing);
            for (i, r) in REASONS.iter().enumerate() {
                if gaps & (1 << i) != 0 {
                    *reasons.entry(r).or_insert(0usize) += 1;
                }
            }
        }
        let Some(mask) = e.mask.filter(|_| !e.mixed) else {
            mixed += 1;
            continue;
        };
        let role = if e.worker { "worker" } else { "operator" };
        let kind = match &card.stop {
            None => "named",
            Some(stop) if stop.why == "park" => "park",
            _ => "gate",
        };
        for (i, r) in REASONS.iter().enumerate() {
            let bit = 1 << i;
            let pair = pairs
                .entry((role, kind, e.language, r, mask & !bit))
                .or_default();
            let side = if mask & bit == 0 {
                pair.last_base = Some(pair.last_base.unwrap_or(e.first).max(e.first));
                &mut pair.before
            } else {
                pair.first_used = Some(pair.first_used.unwrap_or(e.first).min(e.first));
                &mut pair.after
            };
            if missing || !done {
                side.unknown += 1;
                continue;
            }
            side.assessed += 1;
            side.positive += usize::from(gaps != 0);
            side.same_reason += usize::from(gaps & bit != 0);
        }
    }
    let retained = record.since.is_none_or(|t| t <= period.from) && period.from >= now - 30 * 86400;
    let comparisons:Vec<_>=pairs.into_iter().filter_map(|((role,kind,language,reason,other),p)|{
        let at=p.first_used?;
        let a=&p.before;
        let b=&p.after;
        let status=if !p.last_base.is_some_and(|last|last<at){"no ordered baseline"}
            else if language==0 || !history_ok||!retained||unknown+mixed+a.unknown+b.unknown>0{"incomplete coverage"}
            else if a.assessed.min(b.assessed)<10{"small sample"}else{"observed"};
        let delta = if status == "observed" {
            Some(100. * (b.same_reason as f64 / b.assessed as f64
                - a.same_reason as f64 / a.assessed as f64))
        } else {
            None
        };
        Some(json!({"writer":role,"kind":kind,"language":language,"reason":reason,"other_checks":other,
            "first_used":at,"before":a,"after":b,"status":status,"percentage_points":delta}))
    }).collect();
    let findings: Vec<_> = findings
        .into_iter()
        .map(|(key, count)| json!({"key":key,"count":count}))
        .collect();
    json!({"assessed":assessed,"positive":positive,"unknown":unknown,"partial":partial,"open":open,
        "open_positive":open_positive,"finalized":finalized,"missing":coverage,
        "excluded":excluded,"unknown_exposure":mixed,"reasons":reasons,"findings":findings,
        "complete_window":retained,"comparisons":comparisons})
}
