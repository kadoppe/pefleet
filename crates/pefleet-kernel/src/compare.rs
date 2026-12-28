//! The numbers of two periods side by side, from what `insights.rs` found in each of them.
//!
//! This says what is different, and not why. What is divided by what decides whether two periods can be compared at
//! all: they can differ in length, in how many goals got done, and in the steps that these had.

use std::cmp::Reverse;
use std::collections::BTreeSet;

use serde::Serialize;

use crate::card_times::CardInsights;
use crate::insights::{AGAIN, Cause, Holder, Insights, Kind, StepInsights, WhyNot};

/// So many goals have to be done in each period, or nobody can tell whether something is different. With fewer, a
/// single long one moves every number that is divided by them.
pub const DONE_MIN: usize = 10;

const DAY: i64 = 86_400;

/// This is what `pefleet insights --compare-since TIME --json` prints.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Comparison {
    /// Why nobody can tell whether something is different. Empty if nothing speaks against it
    pub doubts: Vec<Doubt>,
    /// In the order of [`What`]
    pub numbers: Vec<Number>,
    pub before: Insights,
    pub after: Insights,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Doubt {
    pub period: Side,
    pub why: Why,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Before,
    After,
}

/// Not [`WhyNot`], whose `few_goals` is about goals that moved, and fewer of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    NoHistory,
    /// Fewer than [`DONE_MIN`] goals got done.
    FewDone,
    /// Nobody knows where goals were for too much of the time.
    Holes,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Number {
    #[serde(flatten)]
    pub what: What,
    pub unit: Unit,
    /// None if it is not known, or if there was nothing to divide by
    pub before: Option<i64>,
    pub after: Option<i64>,
    /// `after` minus `before`, as they are here. None if one of them is
    pub difference: Option<i64>,
    /// How many goals waited, or how many visits to the step ended. For cards, how many answers there were, or how many
    /// gates had no card. For park stops, how many distinct goals stopped for this reason.
    pub counts: Option<Counts>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Counts {
    /// None if nothing is recorded for the period
    pub before: Option<usize>,
    pub after: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum What {
    Done,
    DoneRate,
    /// The goals whose last step this was
    DoneAfter {
        step: String,
    },
    /// One cause of waiting, as in [`Cause`]
    Waited {
        kind: Kind,
        name: Option<String>,
        used_by: Option<String>,
        holder: Option<Holder>,
    },
    WaitedOther,
    WaitedTotal,
    InLineStart,
    InLineEnd,
    Worked {
        step: String,
    },
    SlotsFull,
    /// Goals that had not started, although nothing that they come after was left
    ReadyEnd,
    WaitedToStart,
    AtGates,
    /// For quick decisions. This is part of the time at gates.
    AtQuickGates,
    Parked,
    ParkStops {
        reason: crate::times::ParkReason,
    },
    /// Waiting for what parked goals held. This is part of the waiting above.
    HeldByParked,
    /// Nobody worked, and a goal was at a gate or parked.
    Alone,
    CardsWritten,
    CardsAnswered,
    AnswerMedian,
    AnswerLongest,
    /// The cards without an answer at the end
    CardsWaiting,
    CardsWaitingLongest,
    /// From an answer to the agent that took it
    TakeMedian,
    TakeLongest,
    /// Time at gates about which there was no card
    WithoutCard,
    /// Time at the other gates until their card was written
    BeforeCard,
    Fixes {
        step: String,
        check: String,
    },
    SentBack {
        step: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Stops,
    Goals,
    Cards,
    /// As it is, and divided by nothing
    Secs,
    GoalsPerDay,
    PercentOfDone,
    SecsPerDone,
    /// For each visit to the step that ended. Not every goal has every step. And of those that are there at a border, a
    /// part of the work is in each period, so they must not count in both.
    SecsPerVisit,
    PercentOfTime,
    #[serde(rename = "per_100_visits")]
    Per100Visits,
}

pub fn compare(before: Insights, after: Insights) -> Comparison {
    let mut doubts = doubts(Side::Before, &before);
    doubts.extend(self::doubts(Side::After, &after));
    let both = Both([&before, &after]);
    let mut numbers = both.done();
    numbers.extend(both.waiting());
    numbers.extend(both.steps());
    numbers.extend(both.slots_and_person());
    numbers.extend(both.cards());
    numbers.extend(both.again());
    numbers.extend(both.parks());
    Comparison {
        doubts,
        numbers,
        before,
        after,
    }
}

fn doubts(period: Side, found: &Insights) -> Vec<Doubt> {
    let why = match known(found) {
        false => vec![Why::NoHistory],
        true => {
            let few = (found.done.len() < DONE_MIN).then_some(Why::FewDone);
            let holes = found.has_holes().then_some(Why::Holes);
            few.into_iter().chain(holes).collect()
        }
    };
    why.into_iter().map(|why| Doubt { period, why }).collect()
}

/// Without a history, all numbers are 0 in [`Insights`], although nobody knows them.
fn known(found: &Insights) -> bool {
    found.why_not != Some(WhyNot::NoHistory)
}

/// To the nearest whole number. None if there is nothing to divide by
fn part(value: i64, by: i64) -> Option<i64> {
    (by > 0).then(|| value.saturating_add(by / 2) / by)
}

fn int(count: usize) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

fn per_done(found: &Insights, secs: i64) -> Option<i64> {
    part(secs, int(found.done.len()))
}

fn percent_of_time(found: &Insights, secs: i64) -> Option<i64> {
    part(secs * 100, found.to - found.from)
}

/// Do two causes say the same?
fn same(a: &Cause, b: &Cause) -> bool {
    (a.kind, &a.name, &a.used_by, a.holder) == (b.kind, &b.name, &b.used_by, b.holder)
}

/// The earlier period and the later one
struct Both<'a>([&'a Insights; 2]);

impl Both<'_> {
    /// A number from its two values. What nobody knows has none, whatever was found.
    fn row(
        &self,
        what: What,
        unit: Unit,
        values: [Option<i64>; 2],
        counts: Option<[usize; 2]>,
    ) -> Number {
        let known = self.0.map(known);
        let before = values[0].filter(|_| known[0]);
        let after = values[1].filter(|_| known[1]);
        let counts = counts.map(|counts| Counts {
            before: known[0].then_some(counts[0]),
            after: known[1].then_some(counts[1]),
        });
        Number {
            what,
            unit,
            before,
            after,
            difference: before.zip(after).map(|(before, after)| after - before),
            counts,
        }
    }

    fn number(&self, what: What, unit: Unit, value: impl Fn(&Insights) -> Option<i64>) -> Number {
        self.row(what, unit, self.0.map(value), None)
    }

    fn done(&self) -> Vec<Number> {
        let count = |found: &Insights| Some(int(found.done.len()));
        let rate = |found: &Insights| part(int(found.done.len()) * DAY, found.to - found.from);
        let mut numbers = vec![
            self.number(What::Done, Unit::Goals, count),
            self.number(What::DoneRate, Unit::GoalsPerDay, rate),
        ];
        let after = |found: &Insights, step: &str| {
            let done = found.done.iter().filter(|done| done.last_step == step);
            int(done.count())
        };
        let all = self.0.iter().flat_map(|found| &found.done);
        let steps: BTreeSet<&String> = all.map(|done| &done.last_step).collect();
        let mut steps: Vec<&String> = steps.into_iter().collect();
        steps.sort_by_key(|step| {
            Reverse(self.0.map(|found| after(found, step)).iter().sum::<i64>())
        });
        numbers.extend(steps.into_iter().map(|step| {
            let what = What::DoneAfter { step: step.clone() };
            let share = |found: &Insights| per_done(found, after(found, step) * 100);
            self.number(what, Unit::PercentOfDone, share)
        }));
        numbers
    }

    /// Each cause that is worth a line in one of the periods, with what it was in both
    fn waiting(&self) -> Vec<Number> {
        let mut causes: Vec<Cause> = Vec::new();
        for cause in self.0.iter().flat_map(|found| found.named_causes().0) {
            if !causes.iter().any(|known| same(known, &cause)) {
                causes.push(cause);
            }
        }
        let all = self.0.map(|found| found.all_causes().0);
        let sums = |cause: &Cause| {
            all.each_ref().map(|all| {
                let here = all.iter().find(|one| same(one, cause));
                here.map_or((0, 0), |here| (here.secs, here.goals.len()))
            })
        };
        let secs_per_done = |what, secs: [i64; 2], goals| {
            let values = [per_done(self.0[0], secs[0]), per_done(self.0[1], secs[1])];
            self.row(what, Unit::SecsPerDone, values, goals)
        };
        let mut named = [0, 0];
        let mut numbers: Vec<Number> = Vec::new();
        for cause in causes {
            let [(before, some), (after, others)] = sums(&cause);
            named = [named[0] + before, named[1] + after];
            let what = What::Waited {
                kind: cause.kind,
                name: cause.name,
                used_by: cause.used_by,
                holder: cause.holder,
            };
            numbers.push(secs_per_done(what, [before, after], Some([some, others])));
        }
        numbers.sort_by_key(|number| Reverse(number.before.max(number.after)));
        let total = self.0.map(Insights::waited);
        let other = [total[0] - named[0], total[1] - named[1]];
        let goals = self.0.map(|found| {
            let goals = found.waiting.iter().flat_map(|part| &part.goals);
            goals.collect::<BTreeSet<_>>().len()
        });
        numbers.push(secs_per_done(What::WaitedOther, other, None));
        numbers.push(secs_per_done(What::WaitedTotal, total, Some(goals)));
        let start = |found: &Insights| Some(int(found.in_line.start));
        let end = |found: &Insights| Some(int(found.in_line.end));
        numbers.push(self.number(What::InLineStart, Unit::Goals, start));
        numbers.push(self.number(What::InLineEnd, Unit::Goals, end));
        numbers
    }

    /// The steps of both periods, each once
    fn each_step(&self) -> Vec<&StepInsights> {
        let mut steps: Vec<&StepInsights> = Vec::new();
        for step in self.0.iter().flat_map(|found| &found.steps) {
            if !steps.iter().any(|known| known.step == step.step) {
                steps.push(step);
            }
        }
        steps
    }

    /// A number about a step, for the visits that ended
    fn at(
        &self,
        what: What,
        unit: Unit,
        name: &str,
        value: impl Fn(&StepInsights) -> i64,
    ) -> Number {
        let each = |found: &Insights| {
            let step = found.step(name)?;
            part(value(step), int(step.ended))
        };
        let ended = self
            .0
            .map(|found| found.step(name).map_or(0, |step| step.ended));
        self.row(what, unit, self.0.map(each), Some(ended))
    }

    /// Is this so for the step in one of the periods?
    fn once(&self, name: &str, so: impl Fn(&StepInsights) -> bool) -> bool {
        let mut steps = self.0.iter().filter_map(|found| found.step(name));
        steps.any(so)
    }

    fn steps(&self) -> Vec<Number> {
        let steps = self.each_step().into_iter();
        let worked = steps.filter(|step| self.once(&step.step, |step| step.working > 0));
        let number = |step: &StepInsights| {
            let what = What::Worked {
                step: step.step.clone(),
            };
            self.at(what, Unit::SecsPerVisit, &step.step, |step| step.working)
        };
        worked.map(number).collect()
    }

    fn slots_and_person(&self) -> Vec<Number> {
        let full = |found: &Insights| percent_of_time(found, found.slots.full_secs);
        let ready = |found: &Insights| found.not_started.end.map(int);
        let to_start = |found: &Insights| per_done(found, found.not_started.waited_secs?);
        let gates = |found: &Insights| per_done(found, found.person.gate_secs);
        let quick = |found: &Insights| per_done(found, found.person.quick_secs);
        let parked = |found: &Insights| per_done(found, found.person.parked_secs);
        let held = |found: &Insights| per_done(found, found.held_by_parked());
        let alone = |found: &Insights| percent_of_time(found, found.person.alone_secs);
        let mut numbers = vec![
            self.number(What::SlotsFull, Unit::PercentOfTime, full),
            self.number(What::ReadyEnd, Unit::Goals, ready),
            self.number(What::WaitedToStart, Unit::SecsPerDone, to_start),
            self.number(What::AtGates, Unit::SecsPerDone, gates),
            self.number(What::Parked, Unit::SecsPerDone, parked),
            self.number(What::HeldByParked, Unit::SecsPerDone, held),
            self.number(What::Alone, Unit::PercentOfTime, alone),
        ];
        // Most pipelines have no such gate.
        if self.0.iter().any(|found| found.person.quick_secs > 0) {
            let gates = numbers.iter().position(|one| one.what == What::AtGates);
            let place = gates.map_or(numbers.len(), |at| at + 1);
            numbers.insert(
                place,
                self.number(What::AtQuickGates, Unit::SecsPerDone, quick),
            );
        }
        numbers
    }

    /// Unlike the others, these are unknown for a period if cards from it may be missing. None at all if neither period
    /// had a card or a gate
    fn cards(&self) -> Vec<Number> {
        let nothing = Some(CardInsights::default());
        if self.0.iter().all(|found| found.cards == nothing) {
            return Vec::new();
        }
        type Value = fn(&Insights, &CardInsights) -> Option<i64>;
        type Count = fn(&CardInsights) -> usize;
        let number = |what, unit, value: Value, count: Option<Count>| {
            let values = self.0.map(|found| value(found, found.cards.as_ref()?));
            let counts = count.map(|count| {
                let [before, after] = self.0.map(|found| found.cards.as_ref().map(count));
                Counts { before, after }
            });
            Number {
                counts,
                ..self.row(what, unit, values, None)
            }
        };
        let (cards, secs) = (Unit::Cards, Unit::Secs);
        let answered: Count = |cards| cards.answered;
        let taken: Count = |cards| cards.taken;
        let gates: Count = |cards| cards.without_card.gates;
        vec![
            number(What::CardsWritten, cards, |_, c| Some(int(c.written)), None),
            number(
                What::CardsAnswered,
                cards,
                |_, c| Some(int(c.answered)),
                None,
            ),
            number(
                What::AnswerMedian,
                secs,
                |_, c| Some(c.to_answer?.median_secs),
                Some(answered),
            ),
            number(
                What::AnswerLongest,
                secs,
                |_, c| Some(c.to_answer?.longest_secs),
                None,
            ),
            number(
                What::CardsWaiting,
                cards,
                |_, c| Some(int(c.waiting.len())),
                None,
            ),
            number(
                What::CardsWaitingLongest,
                secs,
                |_, c| c.waiting.first().map(|wait| wait.secs),
                None,
            ),
            number(
                What::TakeMedian,
                secs,
                |_, c| Some(c.to_take?.median_secs),
                Some(taken),
            ),
            number(
                What::TakeLongest,
                secs,
                |_, c| Some(c.to_take?.longest_secs),
                None,
            ),
            number(
                What::WithoutCard,
                Unit::SecsPerDone,
                |found, c| per_done(found, c.without_card.secs),
                Some(gates),
            ),
            number(
                What::BeforeCard,
                Unit::SecsPerDone,
                |found, c| per_done(found, c.without_card.before_card_secs),
                None,
            ),
        ]
    }

    /// What was done more than once
    fn parks(&self) -> Vec<Number> {
        let reasons: BTreeSet<_> = self
            .0
            .iter()
            .flat_map(|side| side.park_reasons.iter().map(|row| row.reason))
            .collect();
        reasons
            .into_iter()
            .map(|reason| {
                let rows = self
                    .0
                    .map(|side| side.park_reasons.iter().find(|row| row.reason == reason));
                self.row(
                    What::ParkStops { reason },
                    Unit::Stops,
                    rows.map(|row| Some(int(row.map_or(0, |r| r.stops)))),
                    Some(rows.map(|row| row.map_or(0, |r| r.goals))),
                )
            })
            .collect()
    }

    fn again(&self) -> Vec<Number> {
        let mut numbers = Vec::new();
        let steps = self.each_step();
        for name in steps.iter().map(|step| &step.step) {
            let all = self.0.iter().filter_map(|found| found.step(name));
            let mut checks: Vec<&String> = Vec::new();
            for fixes in all.flat_map(|step| &step.fixes) {
                if fixes.times >= AGAIN && !checks.contains(&&fixes.check) {
                    checks.push(&fixes.check);
                }
            }
            numbers.extend(checks.into_iter().map(|check| {
                let what = What::Fixes {
                    step: name.clone(),
                    check: check.clone(),
                };
                self.at(what, Unit::Per100Visits, name, |step| {
                    let mut fixes = step.fixes.iter();
                    let fixes = fixes.find(|fixes| fixes.check == *check);
                    fixes.map_or(0, |fixes| int(fixes.times) * 100)
                })
            }));
        }
        for name in steps.iter().map(|step| &step.step) {
            if self.once(name, |step| step.sent_back >= AGAIN) {
                let what = What::SentBack { step: name.clone() };
                numbers.push(self.at(what, Unit::Per100Visits, name, |step| {
                    int(step.sent_back) * 100
                }));
            }
        }
        numbers
    }
}
