//! Starting a worker and giving it a request, with the attempts that each may take.

use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

use super::{
    Arrival, Fact, Level, Opening, Place, Presence, SendAnswer, StartError, Status, Tell, Terminal,
    Worker,
};

pub struct Pace {
    /// How many rounds to wait for a sign that a prompt arrived.
    pub verify_secs: u32,
    /// How long such a round is. Only tests want another value than a second.
    pub second: Duration,
    /// The time before another attempt to start the agent.
    pub before_retry: Duration,
}

impl Pace {
    pub fn new(verify_secs: u32) -> Self {
        Pace {
            verify_secs,
            second: Duration::from_secs(1),
            before_retry: Duration::from_secs(2),
        }
    }
}

/// The repository and the worktree in which the worker starts.
pub struct Checkout<'a> {
    pub repo: &'a Path,
    pub worktree: &'a Path,
}

/// A start that has failed
#[derive(Debug)]
pub struct NotStarted {
    pub error: StartError,
    /// The place in which the agent did not start. `None` if no place was opened or found for it.
    pub place: Option<Place>,
}

impl From<StartError> for NotStarted {
    fn from(error: StartError) -> Self {
        NotStarted { error, place: None }
    }
}

/// Open a place and start the agent in it. Call this only if the terminal says that the worker is gone.
pub fn launch(
    terminal: &dyn Terminal,
    opening: &Opening,
    checkout: Option<&Checkout>,
    pace: &Pace,
    tell: Tell,
) -> Result<Place, NotStarted> {
    let place = terminal.open(opening)?;
    start_in(terminal, opening, place, checkout, (3, pace), tell)
}

/// One more attempt a while after [`launch`] has failed for a reason that may pass. `opening.old` has the place in which
/// that one left the goal. An agent that is there by now is used, and no other one starts beside it. Nothing is started if
/// nobody can tell that nothing runs there.
pub fn launch_again(
    terminal: &dyn Terminal,
    opening: &Opening,
    checkout: Option<&Checkout>,
    pace: &Pace,
    tell: Tell,
) -> Result<Place, NotStarted> {
    let old = opening.old.place;
    match terminal.state(&opening.old) {
        Presence::NoAnswer => {
            return Err(StartError::Passing {
                why: "cannot start the agent again: the terminal does not answer".into(),
                may_run: true,
            }
            .into());
        }
        Presence::Alive { .. } => {
            return match terminal.wait_for_input(&opening.old) {
                Ok(()) => Ok(old.clone()),
                Err(error) => Err(NotStarted {
                    error,
                    place: Some(old.clone()),
                }),
            };
        }
        Presence::Gone => {}
    }
    let place = terminal.open_again(opening)?;
    start_in(terminal, opening, place, checkout, (1, pace), tell)
}

/// Start the agent in a place that is there, with at most so many attempts.
fn start_in(
    terminal: &dyn Terminal,
    opening: &Opening,
    place: Place,
    checkout: Option<&Checkout>,
    (attempts, pace): (u32, &Pace),
    tell: Tell,
) -> Result<Place, NotStarted> {
    // After a failed attempt, it can be the old one.
    let is_new = place != *opening.old.place;
    if is_new {
        tell(Fact::Place(place.clone()));
    }
    if let Some(Checkout { repo, worktree }) = checkout
        && is_new
        && let Err(why) = terminal.file_under(opening.label, repo, worktree)
    {
        tell(Fact::Log(Level::Info, why));
    }
    let worker = Worker {
        name: opening.old.name,
        place: &place,
    };
    let mut attempt = 1;
    loop {
        match terminal.start(&worker, opening.launch) {
            Ok(()) => return Ok(place),
            Err(StartError::Retry(_) | StartError::Ended { at_once: true, .. })
                if attempt < attempts =>
            {
                attempt += 1;
            }
            Err(error) => {
                let place = Some(place);
                return Err(NotStarted { error, place });
            }
        }
        sleep(pace.before_retry);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delivery {
    Arrived {
        sends: u32,
    },
    /// The agent is at a dialog, so nothing was typed.
    Blocked,
    /// No sign of the prompt after the last attempt.
    Unconfirmed,
    /// No sign of the prompt, but it was typed or may have been, so there was no other attempt.
    NotRepeated,
    /// Nothing was typed, and another attempt would not have helped.
    NotSent,
    /// The terminal did not answer before either attempt, so nothing was typed.
    NoAnswer,
    /// The agent has ended, or something else is in the foreground of its terminal.
    NotInFront {
        /// May an earlier attempt have typed the prompt?
        typed: bool,
        words: String,
    },
    /// Nothing was typed, and the terminal says why.
    Refused(&'static str),
    /// Nothing was typed, because the request is longer than what the terminal takes. Says how much that is.
    TooLong(&'static str),
    /// The agent keeps a record of the messages it gets, and the request is not in it after the last attempt.
    NotRecorded {
        /// How often it was typed
        sends: u32,
    },
    /// The caller did not want another attempt.
    Overtaken,
}

/// What a person can do about a text that is too long
pub const SHORTEN: &str = "Keep the long part in a file, and let the text only name that file";

/// Some terminals have a limit and do not say that it was reached. The lowest that one of them promises is 64 KiB for a
/// message, which also has to hold the marks for line breaks and what goes with the text. So a request up to this
/// length should fit.
const SHOULD_FIT: usize = 32 * 1024;

impl Delivery {
    /// The reason to give up, if it is one. `request` is the text that was to be sent.
    pub fn failure(&self, request: &str) -> Option<String> {
        let length = request.len();
        let why = self.reason(length)?;
        let is_open = matches!(
            self,
            Delivery::Unconfirmed
                | Delivery::NotRepeated
                | Delivery::NotSent
                | Delivery::NotRecorded { .. }
        );
        Some(match is_open && length > SHOULD_FIT {
            true => format!(
                "{why}. The request has {length} bytes, which may be too much for the terminal. {SHORTEN}"
            ),
            false => why,
        })
    }

    fn reason(&self, length: usize) -> Option<String> {
        let why = match self {
            Delivery::Blocked => {
                "the agent is waiting for an approval or an answer (prompt not sent)"
            }
            Delivery::Unconfirmed => "cannot confirm that the prompt arrived (sent twice)",
            Delivery::NotRepeated => {
                "cannot confirm that the prompt arrived (not sent again, because it may have been typed)"
            }
            Delivery::NotSent => {
                "cannot type the prompt into the terminal of the worker (nothing was sent)"
            }
            Delivery::NoAnswer => "the terminal does not answer (prompt not sent)",
            Delivery::NotInFront { typed, words } => {
                let prompt = match typed {
                    true => "the prompt may have been typed",
                    false => "prompt not sent",
                };
                let why = format!("the agent does not run in its terminal any more ({prompt})");
                return Some(match words.trim() {
                    "" => why,
                    words => format!("{why}: {words}"),
                });
            }
            Delivery::NotRecorded { sends } => {
                let times = match sends {
                    1 => "once",
                    _ => "twice",
                };
                return Some(format!(
                    "the agent has recorded no message with the request (typed {times})"
                ));
            }
            Delivery::Refused(why) => why,
            Delivery::TooLong(limit) => {
                return Some(format!(
                    "the request has {length} bytes, but {limit} (prompt not sent). {SHORTEN}"
                ));
            }
            Delivery::Arrived { .. } | Delivery::Overtaken => return None,
        };
        Some(why.into())
    }
}

/// Send a prompt, at most twice. A terminal that knows more than "the command succeeded" decides
/// whether there may be a second attempt: only if nothing was typed. With any other terminal, "it did
/// not arrive" and "it arrived but we missed it" look the same, and beyond two attempts the risk of
/// giving the same work twice outweighs the benefit.
///
/// `go_on` is asked before each attempt, because a person may have acted on the goal meanwhile.
pub fn deliver(
    terminal: &dyn Terminal,
    worker: &Worker,
    text: &str,
    pace: &Pace,
    go_on: &mut dyn FnMut() -> bool,
    tell: Tell,
) -> Delivery {
    deliver_to(
        terminal,
        worker,
        text,
        pace,
        go_on,
        Evidence::Status(None),
        tell,
    )
}

type Receipt<'a> = Box<dyn FnMut() -> bool + 'a>;

pub enum Evidence<'a> {
    /// Wait until the initial terminal and queue checks have finished to take the snapshot.
    BeforeSend(&'a mut dyn FnMut() -> Option<Receipt<'a>>),
    /// Status is sufficient. An optional receipt can also confirm, never disprove delivery.
    Status(Option<Receipt<'a>>),
    /// Status may change during startup even when the agent lost the text.
    Record(&'a mut dyn FnMut() -> Arrival),
}

impl Evidence<'_> {
    fn confirmed(&mut self) -> bool {
        match self {
            Self::Status(Some(check)) => check(),
            _ => false,
        }
    }

    fn arrival(&mut self) -> Option<Arrival> {
        match self {
            Self::Record(read) => Some(read()),
            _ => self.confirmed().then_some(Arrival::Arrived),
        }
    }
}

/// The same as [`deliver`], for an agent that keeps a record of the messages it gets. Evidence::Record says what is in it since
/// before the first attempt. Only that record then tells whether the text has arrived, and the status of the agent does
/// not: an agent that is still coming up changes it by itself, and may lose what is typed meanwhile. A second attempt
/// follows only if the record has no message at all since then, and if the terminal allows one.
pub fn deliver_to(
    terminal: &dyn Terminal,
    worker: &Worker,
    text: &str,
    pace: &Pace,
    go_on: &mut dyn FnMut() -> bool,
    mut record: Evidence,
    tell: Tell,
) -> Delivery {
    let delivery = attempts(
        terminal,
        worker,
        text,
        pace,
        Request::Ordinary(go_on),
        &mut record,
        tell,
    );
    if matches!(delivery, Delivery::NotRecorded { .. }) {
        let screen = terminal.read(worker).unwrap_or_default();
        let lines: Vec<&str> = screen
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        let last = lines[lines.len().saturating_sub(SCREEN_LINES)..].join(" | ");
        let text = match last.trim() {
            "" => "the screen of the worker is empty, or the terminal does not show it".into(),
            last => format!("the screen of the worker ends with: {last}"),
        };
        tell(Fact::Log(Level::Warn, text));
    }
    delivery
}

/// The worker already has a request. Its current activity says nothing about this addition,
/// and repeating it after an uncertain delivery could give it the same work twice.
pub fn add_instructions(
    terminal: &dyn Terminal,
    worker: &Worker,
    text: &str,
    pace: &Pace,
    go_on: &mut dyn FnMut() -> bool,
    mut record: Evidence,
    tell: Tell,
) -> Delivery {
    attempts(
        terminal,
        worker,
        text,
        pace,
        Request::Addition(go_on),
        &mut record,
        tell,
    )
}

enum Request<'a> {
    Ordinary(&'a mut dyn FnMut() -> bool),
    Addition(&'a mut dyn FnMut() -> bool),
}

/// How many lines of the screen a person sees when a request is not in the record
const SCREEN_LINES: usize = 5;

fn attempts(
    terminal: &dyn Terminal,
    worker: &Worker,
    text: &str,
    pace: &Pace,
    mut request: Request,
    record: &mut Evidence,
    tell: Tell,
) -> Delivery {
    let mut silent = 0;
    let mut typed = false;
    let mut pending_warning = None;
    let mut sends = 0;
    // Did the record say that the text is not there? Otherwise the status was the sign.
    let mut by_record = false;
    for attempt in 1..=2 {
        if let Request::Ordinary(go_on) = &mut request
            && !go_on()
        {
            if let Some(warning) = pending_warning {
                tell(warning);
            }
            return Delivery::Overtaken;
        }
        let presence = terminal.state(worker);
        // During this lookup the first send may have reached the transcript,
        // even if the terminal has stopped answering.
        if let Some(warning) = pending_warning.take() {
            if record.confirmed() {
                return Delivery::Arrived { sends: 1 };
            }
            tell(warning);
        }
        let sent = send_once(terminal, worker, text, pace, record, &mut request, presence);
        match sent {
            Sent::Overtaken => return Delivery::Overtaken,
            Sent::Arrived { alone } => {
                if !alone {
                    let text = "the prompt arrived together with other text, maybe a draft from the input line";
                    tell(Fact::Log(Level::Warn, text.into()));
                }
                return Delivery::Arrived { sends: attempt };
            }
            Sent::Blocked => return Delivery::Blocked,
            Sent::Impossible => return Delivery::NotSent,
            Sent::Refused(why) => return Delivery::Refused(why),
            Sent::TooLong(limit) => return Delivery::TooLong(limit),
            // Nobody is there for another attempt.
            Sent::NotInFront => {
                let words = terminal.last_words(worker);
                return Delivery::NotInFront { typed, words };
            }
            Sent::Silent => {
                silent += 1;
                let text = format!("the terminal does not answer (attempt {attempt})");
                tell(Fact::Log(Level::Warn, text));
            }
            Sent::NoSign { again, recorded } => {
                typed = true;
                sends += 1;
                by_record |= recorded;
                let warning = Fact::Log(
                    Level::Warn,
                    format!("cannot confirm that the prompt arrived (attempt {attempt})"),
                );
                if attempt == 1
                    && matches!(again, Retry::Accepted)
                    && matches!(record, Evidence::Status(Some(_)))
                {
                    pending_warning = Some(warning);
                } else {
                    tell(warning);
                }
                if matches!(again, Retry::Never) {
                    return match by_record {
                        true => Delivery::NotRecorded { sends },
                        false => Delivery::NotRepeated,
                    };
                }
            }
        }
    }
    match (silent, by_record) {
        (2, _) => Delivery::NoAnswer,
        (_, true) => Delivery::NotRecorded { sends },
        (_, false) => Delivery::Unconfirmed,
    }
}

enum Retry {
    Never,
    NotTyped,
    Accepted,
}

enum Sent {
    Overtaken,
    Arrived {
        /// Was there no other text with it, as far as anybody knows?
        alone: bool,
    },
    NoSign {
        /// May it be sent again?
        again: Retry,
        /// Has the record of the agent been asked, and has it not shown the text?
        recorded: bool,
    },
    Blocked,
    Impossible,
    NotInFront,
    Refused(&'static str),
    TooLong(&'static str),
    /// The terminal did not answer before anything was typed.
    Silent,
}

/// Send a prompt and confirm from a change of the status that it arrived, unless the terminal or the record of the agent
/// knows better.
fn send_once(
    terminal: &dyn Terminal,
    worker: &Worker,
    text: &str,
    pace: &Pace,
    record: &mut Evidence,
    request: &mut Request,
    presence: Presence,
) -> Sent {
    let before = match presence {
        Presence::Gone => return Sent::NotInFront,
        Presence::NoAnswer => return Sent::Silent,
        Presence::Alive {
            status: Status::Blocked,
            ..
        } => return Sent::Blocked,
        Presence::Alive { marker, .. } => marker,
    };
    if let Request::Addition(go_on) = request
        && !go_on()
    {
        return Sent::Overtaken;
    }
    let addition = matches!(request, Request::Addition(_));
    if let Evidence::BeforeSend(snapshot) = record {
        *record = Evidence::Status(snapshot());
    }
    let by_record = matches!(record, Evidence::Record(_));
    let again = match terminal.send(worker, text) {
        SendAnswer::Unknown if addition && !by_record => {
            if record.confirmed() {
                return Sent::Arrived { alone: true };
            }
            return Sent::NoSign {
                again: Retry::Never,
                recorded: false,
            };
        }
        SendAnswer::NotTyped => {
            return Sent::NoSign {
                again: Retry::NotTyped,
                recorded: false,
            };
        }
        SendAnswer::AtDialog => return Sent::Blocked,
        SendAnswer::Accepted if !addition => Retry::Accepted,
        SendAnswer::Typed | SendAnswer::Unknown | SendAnswer::Accepted => Retry::Never,
        SendAnswer::Arrived { alone } => return Sent::Arrived { alone },
        SendAnswer::NoSign => {
            return Sent::NoSign {
                again: Retry::Never,
                recorded: false,
            };
        }
        SendAnswer::CannotType => return Sent::Impossible,
        SendAnswer::NotInFront => return Sent::NotInFront,
        SendAnswer::NoAnswer => return Sent::Silent,
        SendAnswer::Refused(why) => return Sent::Refused(why),
        SendAnswer::TooLong(limit) => return Sent::TooLong(limit),
    };
    let mut has_arrived = || record.arrival();
    for _ in 0..pace.verify_secs {
        match terminal.state(worker) {
            // The record decides.
            Presence::Alive { .. } if by_record => {}
            // A short turn can finish before we see "working". A new marker means the prompt arrived.
            Presence::Alive { status, marker }
                if marker != before
                    || (!addition && matches!(status, Status::Working | Status::Blocked)) =>
            {
                return Sent::Arrived { alone: true };
            }
            Presence::Alive { .. } | Presence::Gone => {}
            // Each look could take as long as this one. What became of the text stays unknown, unless the record tells.
            Presence::NoAnswer => {
                return match has_arrived() {
                    Some(Arrival::Arrived) => Sent::Arrived { alone: true },
                    // The terminal is what fails, and the person is told that.
                    _ => Sent::NoSign {
                        again: Retry::Never,
                        recorded: false,
                    },
                };
            }
        }
        if has_arrived() == Some(Arrival::Arrived) {
            return Sent::Arrived { alone: true };
        }
        sleep(pace.second);
    }
    let recorded = by_record;
    match has_arrived() {
        None | Some(Arrival::Nothing) => Sent::NoSign { again, recorded },
        Some(Arrival::Arrived) => Sent::Arrived { alone: true },
        // Something was submitted, so another attempt could give the same work twice.
        Some(Arrival::Other) => Sent::NoSign {
            again: Retry::Never,
            recorded,
        },
    }
}
