//! What `history.jsonl` says about the past: where each goal was and when, which daemons ran, and where something is
//! missing. This only reads the lines. `insights.rs` says what follows from them.

use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroUsize;

use serde_json::Value;

use crate::json::get;
use crate::status::Time;
use crate::times::{Move, State};

/// What is known about a time
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Past {
    /// When the history begins. None if there is none
    pub since: Option<Time>,
    /// In the order in which they began
    pub stays: Vec<Stay>,
    pub runs: Vec<Run>,
    /// The lines about goals themselves, in the order of the file
    pub moves: Vec<Move>,
    pub holes: Vec<Hole>,
}

/// A goal was in one state at one step.
#[derive(Clone, Debug, PartialEq)]
pub struct Stay {
    pub goal: String,
    /// The theme that the goal had when it came there. The time counts for that one, also if it has another one by now.
    pub theme: Option<String>,
    pub step: String,
    pub index: usize,
    pub of: usize,
    pub gate: bool,
    /// It waited for a quick decision.
    pub quick_decision: bool,
    pub resources: Vec<String>,
    pub state: State,
    pub from: Time,
    /// None for the last thing that is known about the goal. If the queue says something else by now, an older
    /// pefleet or a person has moved it since, and nobody knows when.
    pub to: Option<Time>,
}

/// A daemon ran, with this limit of goals at once.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub pid: u64,
    pub version: Option<String>,
    pub limit: u64,
    /// How many goals could hold a resource at the same time, as in the settings. None if the line does not say it
    pub places: Option<BTreeMap<String, NonZeroUsize>>,
    pub from: Time,
    /// None if nothing tells of its end. It runs, or was killed. If another one has started since, this is the last time
    /// at which a goal went on without a person.
    pub to: Option<Time>,
}

/// Lines are missing, so nobody knows where the goal was in this time.
#[derive(Clone, Debug, PartialEq)]
pub struct Hole {
    pub goal: String,
    pub from: Time,
    pub to: Time,
}

impl Stay {
    /// The present place of a goal, from [`crate::times::present`]. None if nobody knows since when it has been there
    pub fn of(place: Move) -> Option<Stay> {
        let from = place.since?;
        Stay::begun(place, from)
    }

    fn begun(line: Move, from: Time) -> Option<Stay> {
        Some(Stay {
            goal: line.goal,
            theme: line.theme,
            step: line.step,
            index: line.index,
            of: line.of,
            gate: line.gate,
            quick_decision: line.quick_decision,
            resources: line.resources,
            state: line.state?,
            from,
            to: None,
        })
    }
}

impl Past {
    /// Read the lines of a history, oldest first. Those that say nothing that is known here are passed over.
    pub fn read(lines: impl Iterator<Item = Value>) -> Past {
        let mut past = Past::default();
        // What each goal is doing, the running daemon, and the last sign of it
        let mut open: HashMap<String, Stay> = HashMap::new();
        let mut running: Option<Run> = None;
        let mut sign = 0;
        for line in lines {
            let number = |key| get(&line, key).as_u64();
            let Some(at) = get(&line, "at").as_i64() else {
                continue;
            };
            // The clock can have been set back.
            past.since = Some(past.since.map_or(at, |since| since.min(at)));
            let end = |run: Run, to: Time| Run {
                to: Some(to.max(run.from)),
                ..run
            };
            match get(&line, "event").as_str() {
                Some("run") => {
                    past.runs.extend(running.take().map(|run| end(run, sign)));
                    running = number("pid").zip(number("limit")).map(|(pid, limit)| Run {
                        pid,
                        version: get(&line, "version").as_str().map(String::from),
                        limit,
                        places: serde_json::from_value(get(&line, "places").clone()).ok(),
                        from: at,
                        to: None,
                    });
                }
                Some("stop") => {
                    let ended = running.take_if(|run| Some(run.pid) == number("pid"));
                    past.runs.extend(ended.map(|run| end(run, at)));
                }
                event => {
                    if let Some(
                        "launch" | "start" | "wait" | "arrive" | "errand" | "return" | "fix",
                    ) = event
                    {
                        sign = at;
                    }
                    if let Ok(line) = serde_json::from_value::<Move>(line) {
                        past.moves.push(line.clone());
                        // After a fix, the goal stays where it is.
                        if line.event != "fix" {
                            past.change(&mut open, line);
                        }
                    }
                }
            }
        }
        past.stays.extend(open.into_values());
        past.stays
            .sort_by(|a, b| (a.from, &a.goal).cmp(&(b.from, &b.goal)));
        past.runs.extend(running);
        past
    }

    /// Let a goal move, and keep where it was until then. If the line does not fit what is known, something in between
    /// is missing, and nobody knows when that ended.
    fn change(&mut self, open: &mut HashMap<String, Stay>, line: Move) {
        let before = open.remove(&line.goal);
        let fits = |stay: &Stay| {
            line.was == Some(stay.state.at(&stay.step)) && line.since == Some(stay.from)
        };
        match before {
            Some(stay) if fits(&stay) => self.stays.push(Stay {
                to: Some(line.at.max(stay.from)),
                ..stay
            }),
            Some(stay) => self.hole(&line, stay.from),
            None if line.was.is_some() => {
                let begin = line.since.or(self.since);
                self.hole(&line, begin.unwrap_or(line.at));
            }
            None => {}
        }
        let (goal, at) = (line.goal.clone(), line.at);
        if let Some(stay) = Stay::begun(line, at) {
            open.insert(goal, stay);
        }
    }

    fn hole(&mut self, line: &Move, from: Time) {
        if from < line.at {
            self.holes.push(Hole {
                goal: line.goal.clone(),
                from,
                to: line.at,
            });
        }
    }
}
