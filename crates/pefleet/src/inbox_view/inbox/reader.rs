//! What the keys do in `inbox`: what the person has chosen and seen, and what they are about to answer.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::super::field::{Field, Typed};
use super::super::object::{number, text as text_of};
use super::entries::{CHANGED, Entries, Entry, FOR_WORKER, PAUSED, Reading};
use super::{Give, Opened, Say};
use crate::screen::Key;

/// For how long an answer can be missing in the list because that is from before it. After that, the answer is gone again:
/// a round or another inbox was faster than the look.
const ON_ITS_WAY: Duration = Duration::from_secs(5);

/// An entry as it was when the person began to answer it
#[derive(Clone)]
pub struct Held {
    key: String,
    name: String,
    queue: Option<String>,
    pub value: Value,
    /// Is it not in the list any more?
    pub is_gone: bool,
    pub writes: Writes,
}

/// What a text does that the person writes
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Writes {
    /// It goes into the card, for an agent.
    #[default]
    Answer,
    /// It sends the goal back to its worker.
    Reject,
    /// Its worker answers it, and changes nothing.
    Ask,
}

impl Held {
    fn of(entry: &Entry) -> Held {
        Held {
            key: entry.key.clone(),
            name: entry.name.clone(),
            queue: entry.queue.map(String::from),
            value: entry.value.clone(),
            is_gone: false,
            writes: Writes::Answer,
        }
    }

    /// The same, for a text that goes to the worker
    fn to_worker(entry: &Entry, writes: Writes) -> Held {
        Held {
            writes,
            ..Held::of(entry)
        }
    }

    /// Where the text is kept that was not sent. One to an agent is none for the worker, what has to change is no question,
    /// and both are about one stop of the goal.
    fn draft(&self) -> String {
        match self.writes {
            Writes::Answer => self.key.clone(),
            Writes::Reject => self.entry().visit(),
            Writes::Ask => format!("{}\n?", self.entry().visit()),
        }
    }

    /// Can a text for this still go to that entry? What is for the worker is about one stop.
    fn may_go_to(&self, entry: &Entry) -> bool {
        self.writes == Writes::Answer
            || (entry.stop() == self.entry().stop() && entry.value["no_pr"] == self.value["no_pr"])
    }

    pub fn can_offer_land(&self) -> bool {
        self.writes == Writes::Answer
            && self.entry().offers("land")
            && self.value["land_unavailable"].is_null()
    }

    fn current_land(&self, entry: &Entry) -> bool {
        entry.key == self.key
            && entry.offers("land")
            && entry.value["land_unavailable"].is_null()
            && entry.stop() == self.entry().stop()
            && entry.work() == self.entry().work()
            && ["id", "card", "land"]
                .iter()
                .all(|k| entry.value[*k] == self.value[*k])
    }

    pub fn entry(&self) -> Entry<'_> {
        Entry {
            key: self.key.clone(),
            name: self.name.clone(),
            queue: self.queue.as_deref(),
            value: &self.value,
            rank: number(&self.value, "rank").unwrap_or(2),
            since: number(&self.value, "since"),
        }
    }
}

/// The last answer that this view has taken, for taking it back from anywhere in the list
pub struct Last {
    pub handoff: Option<String>,
    key: String,
    name: String,
    /// As it is in the entry once that is looked at again
    given: Value,
    /// Has no other key been pressed since? Then this is what the person means, whatever is chosen.
    is_fresh: bool,
}

/// Does this entry still look as it did before the answer? The list is only looked up each second.
fn is_as_before(entry: &Entry, before: &Held) -> bool {
    let then = before.entry();
    let same = |key: &str| entry.value[key] == then.value[key];
    entry.key == then.key
        && entry.stop() == then.stop()
        && ["id", "answered", "refused", "no_pr"].into_iter().all(same)
        && entry.value["card"]["answers"] == then.value["card"]["answers"]
}

/// What the keys are for at the moment
#[derive(Default)]
pub enum Mode {
    #[default]
    Look,
    /// Is this really the answer?
    Ask(Held, Say<'static>),
    Write(Held, Field),
    Landing(Held, Field),
    /// Which of these parts does the person want to review? With why there can be more
    Pick(Held, Vec<String>, Option<String>),
    /// Does the person want to end the review that is open? With the question
    Again(Held, Order, String),
    Compare(Held, Value, usize),
}

impl Mode {
    /// The entry that the person is asked about
    fn held(&self) -> Option<&Held> {
        match self {
            Mode::Look => None,
            Mode::Ask(held, _)
            | Mode::Write(held, _)
            | Mode::Landing(held, _)
            | Mode::Pick(held, ..)
            | Mode::Compare(held, ..)
            | Mode::Again(held, ..) => Some(held),
        }
    }

    /// Does one key decide something here?
    pub fn asks(&self) -> bool {
        matches!(
            self,
            Mode::Ask(..)
                | Mode::Landing(..)
                | Mode::Pick(..)
                | Mode::Again(..)
                | Mode::Compare(..)
        )
    }

    fn no_landing(&mut self, why: String) {
        self.edit_again();
        if let Mode::Write(held, _) = self {
            held.value["land_unavailable"] = why.into();
        }
    }

    fn edit_again(&mut self) {
        if matches!(self, Mode::Landing(..))
            && let Mode::Landing(held, field) = std::mem::take(self)
        {
            *self = Mode::Write(held, field);
        }
    }
}

/// What to open in the review tool
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Order {
    /// Null requests a preview, otherwise the preview the person confirmed.
    pub compare: Option<Value>,
    /// The part of a split goal. `None` is the whole
    pub part: Option<String>,
    /// Has the person chosen between the parts already?
    pub is_chosen: bool,
    /// Has the person agreed to end the review that is open?
    pub again: bool,
}

/// What has to be done outside of the view after a key
#[derive(Debug, PartialEq)]
pub enum Act {
    PreviewLand,
    Select,
    Nothing,
    Leave,
    /// The list is another one now.
    Again,
    Diff,
    /// Open the review tool.
    Review(Order),
    Edit,
    /// Send what was asked or written. With `true`, take back the last answer instead.
    Give(bool),
    /// Pause the chosen goal at its gate, or with `false` end that.
    Pause(bool),
}

/// What the person has chosen, what they have seen, and what they are about to answer
#[derive(Default)]
pub struct Reader {
    pub selection: Option<super::selection::Selection>,
    /// A name and not a place, because the list moves
    pub chosen: Option<String>,
    pub at: usize,
    /// The first line of the text that is shown
    pub top: usize,
    /// How far down that can be, and how many lines one step is, as of the last picture
    pub last_top: usize,
    pub page: usize,
    /// Is the text open where only one of the two has room?
    pub open: bool,
    /// Was the text in the last picture? Nobody answers what they cannot see.
    pub reads: bool,
    pub seen: Option<BTreeSet<String>>,
    /// False in a terminal that an agent has opened
    pub can_answer: bool,
    /// Is also in the list what waits for somebody else?
    pub shows_all: bool,
    /// What the person has just answered, or taken back an answer to. It stays in the list until they
    /// choose another one with a key.
    pub kept: Option<String>,
    pub mode: Mode,
    /// What the person has to hear, until the next key
    pub note: Option<String>,
    /// What was written and not sent, for each entry
    pub drafts: BTreeMap<String, String>,
    /// The answers that this view has taken
    pub given: Vec<Value>,
    /// What `u` takes back if the chosen entry has no answer
    pub last: Option<Last>,
    /// What was answered a moment ago, as it was before, until the answer is in view
    pub sent: Vec<(Held, Instant)>,
    /// For each stop of a goal at a gate, its work as it was when the person began to read. It stays when the goal is out of
    /// the list for a while, such as during an errand.
    pub read: BTreeMap<String, (Value, Value)>,
    /// Is the work another one by now? Then there is no yes until they have looked again.
    pub has_changed: bool,
}

impl Reader {
    /// What waits for somebody else is not in the list, unless the person wants to see it or is writing about it.
    pub fn divide<'a>(&self, all: Vec<Entry<'a>>) -> Entries<'a> {
        let held = self.mode.held().map(|held| &held.key);
        let is_shown = |entry: &Entry| {
            !entry.waits_elsewhere()
                || entry.is_in_review()
                || self.shows_all
                || [held, self.kept.as_ref()].contains(&Some(&entry.key))
        };
        let (shown, hidden) = all.into_iter().partition(is_shown);
        Entries { shown, hidden }
    }

    /// Take up what is there now. A new entry changes nothing of what the person is reading. Only if the chosen one is
    /// gone, the one in its place follows, but not while they write about it.
    pub fn settle(&mut self, all: &Entries) {
        let entries = &all.shown[..];
        self.sent.retain(|(sent, at)| {
            at.elapsed() < ON_ITS_WAY && all.each().any(|entry| is_as_before(entry, sent))
        });
        // The first redraw can still show the card from before the save.
        if let Some(last) = &mut self.last
            && last.handoff.is_some()
            && !self.sent.iter().any(|(sent, _)| sent.key == last.key)
            && !all.each().any(|entry| {
                entry.key == last.key
                    && entry.value["monitored"] == true
                    && entry.value["answered"]["state"] == "waiting"
                    && entry.value["answered"]["given"] == last.given
            })
        {
            last.handoff = None;
        }
        // What is there at the start is not new.
        let at_start = || {
            entries
                .iter()
                .filter(|entry| entry.needs_person())
                .map(Entry::news)
                .collect()
        };
        let seen = self.seen.get_or_insert_with(at_start);
        // What waits for somebody else is new once it comes back to the person.
        // A pause leaves the same decision with the person.
        for entry in all
            .each()
            .filter(|entry| entry.waits_elsewhere() && !entry.is_paused())
        {
            seen.remove(&entry.news());
        }
        let here = |key: &String| entries.iter().position(|entry| entry.key == *key);
        let found = self.chosen.as_ref().and_then(here);
        if let Mode::Landing(held, _) = &self.mode
            && !found.is_some_and(|at| held.current_land(&entries[at]))
        {
            self.mode
                .no_landing("The stop or evidence changed. Nothing sent.".into());
        }
        match (&mut self.mode, found) {
            (Mode::Compare(held, ..), found)
                if !found.is_some_and(|at| {
                    let entry = &entries[at];
                    is_as_before(entry, held)
                        && entry.work() == held.entry().work()
                        && entry.value["comparison"] == held.value["comparison"]
                }) =>
            {
                self.mode = Mode::Look;
                self.note = Some("The work changed. Nothing recorded.".into());
            }
            (Mode::Write(held, _), found) => {
                held.is_gone = !found.is_some_and(|at| held.may_go_to(&entries[at]));
            }
            (Mode::Pick(held, ..) | Mode::Again(held, ..), found)
                if !found.is_some_and(|at| entries[at].stop() == held.entry().stop()) =>
            {
                self.mode = Mode::Look;
                self.note = Some("It is not at this gate any more. Nothing was opened.".into());
            }
            (Mode::Ask(..), None) => {
                self.mode = Mode::Look;
                self.note = Some("It is not open any more. Nothing was answered.".into());
            }
            (Mode::Ask(held, _), Some(at)) if entries[at].value["id"] != held.value["id"] => {
                self.mode = Mode::Look;
                self.note = Some("The card has changed. Nothing was answered.".into());
            }
            (Mode::Ask(held, _), Some(at)) if entries[at].stop() != held.entry().stop() => {
                self.mode = Mode::Look;
                self.note = Some("It is not at this gate any more. Nothing was answered.".into());
            }
            (Mode::Ask(held, _), Some(at))
                if held.entry().is_for_pefleet() && entries[at].work() != held.entry().work() =>
            {
                self.mode = Mode::Look;
                self.note = Some(
                    "The work has changed, or git does not answer any more. Nothing was approved."
                        .into(),
                );
            }
            (Mode::Ask(held, Say::Land), Some(at)) if !held.current_land(&entries[at]) => {
                self.mode = Mode::Look;
                self.note = Some("Local landing is no longer available. Nothing recorded.".into());
            }
            (Mode::Ask(held, Say::Yes), Some(at))
                if entries[at].value["verdict"]["next"] != held.value["verdict"]["next"] =>
            {
                self.mode = Mode::Look;
                self.note = Some("Another step comes next by now. Nothing was approved.".into());
            }
            (Mode::Ask(held, Say::Yes), Some(at))
                if held.entry().is_for_pefleet() && !entries[at].offers("yes") =>
            {
                self.mode = Mode::Look;
                self.note = Some("There is an answer already. Look at that first.".into());
            }
            // Another view was faster, or this is the own answer from a moment ago.
            (Mode::Ask(held, _), Some(at))
                if entries[at].value["card"]["answers"] != held.value["card"]["answers"] =>
            {
                self.mode = Mode::Look;
                self.note = Some("There is an answer already. Look at that first.".into());
            }
            _ => {}
        }
        match found {
            Some(at) => self.at = at,
            None if matches!(self.mode, Mode::Write(..)) => return,
            None => {
                let is_chosen = |entry: &&Entry| self.chosen.as_ref() == Some(&entry.key);
                if let Some(entry) = all.hidden.iter().find(is_chosen) {
                    let text = match entry.rank {
                        PAUSED => format!("{} is paused now. h shows it.", entry.name),
                        FOR_WORKER => {
                            format!("{} waits for its worker now. h shows it.", entry.name)
                        }
                        _ => format!("{} waits for others now. h shows it.", entry.name),
                    };
                    self.note.get_or_insert(text);
                }
                self.at = self.at.min(entries.len().saturating_sub(1));
                self.chosen = entries.get(self.at).map(|entry| entry.key.clone());
                (self.top, self.open) = (0, false);
            }
        }
        let chosen = entries.get(self.at);
        let chosen = chosen.filter(|entry| entry.needs_person() || entry.is_paused());
        seen.extend(chosen.map(Entry::news));
        self.compare(entries.get(self.at));
    }

    /// Is the work of the chosen goal still the one that the person has begun to read?
    fn compare(&mut self, entry: Option<&Entry>) {
        let Some(entry) = entry.filter(|entry| entry.is_for_pefleet()) else {
            self.has_changed = false;
            return;
        };
        // While git is silent, nobody knows, and there is no yes anyway.
        let Some((commit, files)) = entry.work() else {
            // Not what was true of another goal
            let then = self.read.get(&entry.visit());
            self.has_changed &= then.is_some();
            return;
        };
        let then = self.read.entry(entry.visit());
        let (then, then_files) = then.or_insert_with(|| (commit.clone(), files.clone()));
        self.has_changed = (&*then, &*then_files) != (commit, files);
    }

    /// The person looks at this one anew.
    pub fn read_again(&mut self, entry: Option<&Entry>) {
        if let Some(entry) = entry {
            self.read.remove(&entry.visit());
        }
        self.compare(entry);
    }

    pub fn is_new(&self, entry: &Entry) -> bool {
        let seen = self.seen.as_ref();
        entry.needs_person() && seen.is_some_and(|seen| !seen.contains(&entry.news()))
    }

    pub fn reading(&self) -> Reading<'_> {
        match self.can_answer {
            true => Reading::Open(&self.given, self.has_changed),
            false => Reading::Locked,
        }
    }

    /// With `may_send`, enter sends a text. Otherwise it is a new line in it.
    pub fn press(&mut self, key: Key, entries: &Entries, may_send: bool) -> Act {
        // The last picture can be of other entries, or of none if the terminal was too small.
        let choosing = matches!(self.mode, Mode::Landing(..) | Mode::Compare(..));
        self.settle(entries);
        if choosing && !matches!(self.mode, Mode::Landing(..) | Mode::Compare(..)) {
            return Act::Again;
        }
        if matches!(self.mode, Mode::Look) {
            self.note = None;
            if let Some(last) = &mut self.last {
                last.handoff = None;
            }
            return self.look(key, entries);
        }
        // The terminal has become too small to show anything. Leaving still works, and sending does not.
        if !self.reads && key == Key::Enter {
            return Act::Nothing;
        }
        self.note = None;
        match &mut self.mode {
            Mode::Look => {}
            Mode::Compare(_, preview, top) => match key {
                Key::Escape => self.mode = Mode::Look,
                Key::Up | Key::Char('k') => *top = top.saturating_sub(1),
                Key::Down | Key::Char('j') => *top = top.saturating_add(1),
                Key::Enter if may_send && preview["equal"] == true => {
                    return Act::Review(Order {
                        compare: Some(preview.clone()),
                        ..Order::default()
                    });
                }
                _ => {}
            },
            Mode::Landing(..) => match key {
                Key::Escape => self.mode.edit_again(),
                Key::Char('L') if self.reads && may_send => return Act::Give(false),
                Key::Enter if may_send => {
                    self.mode.edit_again();
                    return Act::Give(false);
                }
                _ => {}
            },
            Mode::Ask(..) if key == Key::Enter && may_send => return Act::Give(false),
            Mode::Ask(..) if key == Key::Enter => return Act::Nothing,
            Mode::Ask(..) => {
                self.mode = Mode::Look;
                self.note = Some("Nothing was answered.".into());
            }
            Mode::Pick(_, parts, _) => {
                let number = match key {
                    Key::Char(ch) => ch.to_digit(10).map(|number| number as usize),
                    _ => None,
                };
                let part = number.and_then(|number| parts.get(number.wrapping_sub(1)).cloned());
                if part.is_some() || number == Some(0) {
                    return Act::Review(Order {
                        part,
                        is_chosen: true,
                        compare: None,
                        again: false,
                    });
                }
                self.mode = Mode::Look;
                self.note = Some("Nothing was opened.".into());
            }
            Mode::Again(_, order, _) if key == Key::Enter => {
                let again = true;
                return Act::Review(Order {
                    again,
                    ..order.clone()
                });
            }
            Mode::Again(..) => {
                self.mode = Mode::Look;
                self.note = Some("The review that is open stays.".into());
            }
            Mode::Write(held, field) => match key {
                Key::Up => self.top = self.top.saturating_sub(1),
                Key::Down => self.top = (self.top + 1).min(self.last_top),
                key => match field.press(key, may_send) {
                    Typed::Stays => {}
                    Typed::Editor => return Act::Edit,
                    Typed::Send if held.is_gone => {
                        self.note = Some("It is not open any more, so nothing was sent.".into());
                    }
                    Typed::Send if held.can_offer_land() && field.text() == "y" => {
                        if !self.has_changed
                            && entries
                                .shown
                                .get(self.at)
                                .is_some_and(|e| held.current_land(e))
                        {
                            return Act::PreviewLand;
                        }
                        self.mode
                            .no_landing("The stop or evidence changed. Nothing sent.".into());
                    }
                    Typed::Send => return Act::Give(false),
                    Typed::Close => {
                        match field.text() {
                            text if text.trim().is_empty() => self.drafts.remove(&held.draft()),
                            text => self.drafts.insert(held.draft(), text),
                        };
                        self.mode = Mode::Look;
                    }
                },
            },
        }
        Act::Nothing
    }

    /// A key while nobody asks or writes anything
    fn look(&mut self, key: Key, all: &Entries) -> Act {
        let entries = &all.shown[..];
        if let Some(last) = self.last.as_mut().filter(|_| key != Key::Char('u')) {
            last.is_fresh = false;
        }
        let last = entries.len().saturating_sub(1);
        let to = match key {
            Key::Up | Key::Char('k') => self.at.saturating_sub(1),
            Key::Down | Key::Char('j') => (self.at + 1).min(last),
            Key::Char('g') => 0,
            Key::Char('G') => last,
            _ => self.at,
        };
        if to != self.at {
            self.chosen = Some(entries[to].key.clone());
            self.kept = None;
            self.top = 0;
            self.settle(all);
        }
        // Also if there is no other entry to go to
        if let Key::Up | Key::Down | Key::Char('j' | 'k' | 'g' | 'G') = key {
            self.read_again(entries.get(self.at));
        }
        let half = (self.page / 2).max(1);
        match key {
            Key::Char('q' | '\u{3}') => return Act::Leave,
            Key::Char('d') => return Act::Diff,
            Key::Char(' ') => self.top = (self.top + self.page).min(self.last_top),
            Key::Char('b') => self.top = self.top.saturating_sub(self.page),
            // Ctrl-D and Ctrl-U
            Key::Char('\u{4}') => self.top = (self.top + half).min(self.last_top),
            Key::Char('\u{15}') => self.top = self.top.saturating_sub(half),
            Key::Enter | Key::NewLine => self.open = !entries.is_empty(),
            Key::Escape => self.open = false,
            Key::Char('h') if all.elsewhere() != (0, 0, 0) => {
                self.shows_all = !self.shows_all;
                self.kept = None;
                // The person hides it, so nobody has to say that it is gone.
                let chosen = entries.get(self.at);
                if !self.shows_all && chosen.is_some_and(Entry::waits_elsewhere) {
                    self.chosen = None;
                }
                return Act::Again;
            }
            Key::Char('u') if self.can_answer && self.reads => return self.take_back(all),
            Key::Char('p') if self.can_answer && self.reads => {
                let chosen = entries.get(self.at).filter(|entry| entry.can_pause());
                return match chosen {
                    Some(entry) => {
                        self.open = true;
                        Act::Pause(!entry.is_paused())
                    }
                    None => Act::Nothing,
                };
            }
            Key::Char(ch) if ch.is_ascii() => {
                let chosen = entries.get(self.at);
                let chosen = chosen.filter(|_| self.can_answer && self.reads);
                return chosen.map_or(Act::Nothing, |entry| self.answer(ch, entry));
            }
            Key::Char(_) => {
                self.note = Some("Only letters without an input method are keys here.".into());
            }
            _ => {}
        }
        Act::Nothing
    }

    fn answer(&mut self, key: char, entry: &Entry) -> Act {
        // It stays in view if the terminal gets smaller meanwhile.
        self.open = true;
        let is_for_pefleet = entry.is_for_pefleet();
        let say = match key {
            'L' if entry.offers("land") && !self.has_changed => Say::Land,
            'T' if entry.offers("retry") && !self.has_changed => Say::Retry,
            'f' if entry.value["selectable"] == true => return Act::Select,
            'r' if entry.can_be_reviewed() => return Act::Review(Order::default()),
            'y' if entry.compares() => {
                if self.has_changed {
                    self.read_again(Some(entry));
                }
                return Act::Review(Order {
                    compare: Some(Value::Null),
                    ..Order::default()
                });
            }
            'y' if entry.opens_review_first() && !entry.offers("back") => {
                return Act::Review(Order::default());
            }
            'y' if entry.offers("yes") && self.has_changed => {
                self.note = Some(CHANGED.into());
                return Act::Nothing;
            }
            'y' if entry.offers("yes") => Say::Yes,
            '?' if entry.offers("ask") => {
                return self.write(Held::to_worker(entry, Writes::Ask));
            }
            'n' if entry.offers("no") && is_for_pefleet => {
                return self.write(Held::to_worker(entry, Writes::Reject));
            }
            'n' if entry.offers("no") => Say::No,
            // While an answer is there, that one is the reason.
            'y' | 'n' | '?' if is_for_pefleet && !entry.offers("back") => {
                let why = match key {
                    'y' => "not_yes",
                    'n' => "not_no",
                    _ => "not_ask",
                };
                let why = text_of(&entry.value["verdict"], why);
                self.note = (!why.is_empty()).then(|| why.into());
                return Act::Nothing;
            }
            // As that number, so that the person sees what it means before it is sent.
            'y' if entry.yes_is().is_some() => Say::Option(entry.yes_is().unwrap_or_default()),
            'a' if entry.offers("text") && entry.asks() => {
                return self.write(Held::to_worker(entry, Writes::Reject));
            }
            'a' if entry.offers("text") => return self.write(Held::of(entry)),
            '1'..='9' => {
                let number = key as usize - '0' as usize;
                if number > entry.options().len() {
                    return Act::Nothing;
                }
                Say::Option(number)
            }
            _ => return Act::Nothing,
        };
        self.mode = Mode::Ask(Held::of(entry), say);
        Act::Nothing
    }

    /// The entry whose answer `u` takes back now: the chosen one, or else the one that was answered last. Right after an
    /// answer, it is always that one.
    pub fn back_to<'e, 'a>(&self, all: &'e Entries<'a>) -> Option<&'e Entry<'a>> {
        let chosen = all.shown.get(self.at);
        let chosen = chosen.filter(|entry| entry.offers("back"));
        let Some(last) = &self.last else {
            return chosen;
        };
        if chosen.is_some_and(|entry| entry.key == last.key || !last.is_fresh) {
            return chosen;
        }
        if self.is_at_another_answer(all) {
            return None;
        }
        // Not an answer that somebody else has given there since
        all.each().find(|entry| {
            entry.key == last.key
                && entry.offers("back")
                && entry.value["answered"]["given"] == last.given
        })
    }

    /// Has the person gone to an answer that is not the last one? Then they mean that, also if it is too late for it.
    fn is_at_another_answer(&self, all: &Entries) -> bool {
        let Some(last) = self.last.as_ref().filter(|last| !last.is_fresh) else {
            return false;
        };
        let chosen = all.shown.get(self.at);
        chosen.is_some_and(|entry| entry.was_answered() && entry.key != last.key)
    }

    fn take_back(&mut self, all: &Entries) -> Act {
        self.open = true;
        if self.back_to(all).is_some() {
            return Act::Give(true);
        }
        let gone = |name: &str| format!("The answer to {name} cannot be taken back any more.");
        if self.is_at_another_answer(all) {
            self.note = all.shown.get(self.at).map(|entry| gone(&entry.name));
            return Act::Nothing;
        }
        if let Some(last) = &self.last {
            let name = &last.name;
            let entry = all.each().find(|entry| entry.key == last.key);
            self.note = Some(if self.sent.iter().any(|(sent, _)| sent.key == last.key) {
                format!("The answer to {name} is not in view yet. Press u again in a moment.")
            } else if entry.is_some_and(|entry| entry.offers("back")) {
                format!("{name} has another answer now. Look at that first.")
            } else {
                gone(name)
            });
        }
        Act::Nothing
    }

    /// Where to go after this entry was answered: to the next one that waits for the person, or else to the one above.
    fn next(&self, key: &str, entries: &[Entry]) -> Option<usize> {
        let at = entries.iter().position(|entry| entry.key == key)?;
        let waits = |at: &usize| {
            let entry = &entries[*at];
            let is_sent = self.sent.iter().any(|(sent, _)| is_as_before(entry, sent));
            entry.needs_person() && entry.key != key && !is_sent
        };
        let below = (at + 1..entries.len()).find(waits);
        below.or_else(|| (0..at).rev().find(waits))
    }

    /// Open the place to write, with what was there before.
    fn write(&mut self, held: Held) -> Act {
        let draft = self.drafts.get(&held.draft());
        let field = Field::new(draft.map(String::as_str).unwrap_or_default());
        self.mode = Mode::Write(held, field);
        Act::Nothing
    }

    pub fn preview_land(&mut self, check: &dyn Fn(&Value) -> Result<(), String>) {
        if let Mode::Write(held, _) = &self.mode {
            match check(&held.value) {
                Err(why) => self.mode.no_landing(why),
                Ok(()) => {
                    if let Mode::Write(held, field) = std::mem::take(&mut self.mode) {
                        self.mode = Mode::Landing(held, field);
                    }
                }
            }
        }
    }

    /// Send what was asked or written, or take back the last answer.
    pub fn give(&mut self, all: &Entries, back: bool, give: Give) {
        let entries = &all.shown[..];
        let to_take_back = self.back_to(all).filter(|_| back);
        let result = match &self.mode {
            _ if back => match to_take_back {
                Some(entry) => give(entry.value, Say::Back),
                None => return,
            },
            Mode::Look | Mode::Pick(..) | Mode::Again(..) | Mode::Compare(..) => return,
            Mode::Ask(held, say) => give(&held.value, *say),
            Mode::Landing(held, _) => give(&held.value, Say::Land),
            Mode::Write(held, field) => {
                let text = field.text();
                let text = text.trim();
                let say = match held.writes {
                    Writes::Reject => Say::Reject(text),
                    Writes::Ask => Say::Ask(text),
                    Writes::Answer => Say::Text(text),
                };
                give(&held.value, say)
            }
        };
        if matches!(self.mode, Mode::Landing(..)) {
            self.mode.edit_again();
            if let Err(why) = result {
                self.mode.no_landing(why);
                return;
            }
        }
        if result.is_ok() {
            self.kept = match &self.mode {
                Mode::Look => to_take_back.map(|entry| entry.key.clone()),
                mode => mode.held().map(|held| held.key.clone()),
            };
        }
        match result {
            Err(why) => {
                self.note = Some(why);
                let now = entries.get(self.at);
                match &mut self.mode {
                    // The text stays, and the next enter is for the card as it is now.
                    Mode::Write(held, _) => {
                        let same = |entry: &&Entry| entry.key == held.key && held.may_go_to(entry);
                        if let Some(entry) = now.filter(same) {
                            *held = Held::to_worker(entry, held.writes);
                        }
                    }
                    mode => *mode = Mode::Look,
                }
            }
            Ok(_) if back => {
                self.note = Some("Taken back.".into());
                self.last = None;
                if let Some(entry) = to_take_back {
                    self.sent.retain(|(sent, _)| sent.key != entry.key);
                    // They can move on before the open question is on screen again.
                    if let Some(seen) = &mut self.seen {
                        seen.insert(entry.news());
                    }
                    // The person sees what they can answer anew.
                    if self.chosen.as_ref() != Some(&entry.key) {
                        self.chosen = Some(entry.key.clone());
                        self.top = 0;
                        self.note = Some(format!("Took back the answer to {}.", entry.name));
                    }
                    // To write it better, and not once more
                    let given = &entry.value["answered"]["given"];
                    let held = match text_of(given, "answer") {
                        "text" if entry.asks() => Some(Held::to_worker(entry, Writes::Reject)),
                        "ask" => Some(Held::to_worker(entry, Writes::Ask)),
                        "text" => Some(Held::of(entry)),
                        "no" if entry.is_for_pefleet() => {
                            Some(Held::to_worker(entry, Writes::Reject))
                        }
                        _ => None,
                    };
                    if let Some(held) = held {
                        let text = text_of(given, "text").into();
                        self.drafts.entry(held.draft()).or_insert(text);
                    }
                }
            }
            // pefleet has taken it already, which happens only for a parked goal. So nothing waits and nothing can be taken
            // back. What went to its card goes on below.
            Ok((given, _)) if given["said"].is_string() => {
                let said = text_of(&given, "said").lines().next().unwrap_or_default();
                let text = match text_of(&given, "answer") {
                    _ if !said.is_empty() => said.to_string(),
                    "yes" => "Accepted.".into(),
                    _ => "Sent back.".into(),
                };
                self.note = Some(text);
                if let Mode::Write(held, _) = std::mem::take(&mut self.mode) {
                    self.drafts.remove(&held.draft());
                }
            }
            Ok((given, handoff)) => {
                let text = match &self.mode {
                    Mode::Write(held, _) if held.writes == Writes::Ask => {
                        "Its worker gets this as soon as it can. Until the next round, u takes it back."
                    }
                    Mode::Write(held, _) if held.entry().asks() => {
                        "Its worker gets this with the next round. Until then, u takes it back."
                    }
                    Mode::Write(held, _) if held.writes == Writes::Reject => {
                        "Sent back with the next round. Until then, u takes it back."
                    }
                    Mode::Ask(held, _) if held.entry().is_for_pefleet() => {
                        "Approved with the next round. Until then, u takes it back."
                    }
                    _ => "Sent. u takes it back until somebody has read it.",
                };
                self.note = Some(text.into());
                let mode = std::mem::take(&mut self.mode);
                if let Mode::Write(held, _) = &mode {
                    self.drafts.remove(&held.draft());
                }
                if let Mode::Ask(held, _) | Mode::Write(held, _) = mode {
                    self.answered(held, &given, all, handoff);
                }
                self.given.push(given);
            }
        }
    }

    /// Remember this answer, and go on to what waits next. After a question for the worker, the person still has to decide
    /// about the same goal.
    fn answered(&mut self, held: Held, given: &Value, all: &Entries, handoff: Option<String>) {
        self.last = Some(Last {
            handoff,
            key: held.key.clone(),
            name: held.name.clone(),
            given: given.clone(),
            is_fresh: true,
        });
        // As it is now, and not as it was when they began to write
        let now = all.each().find(|entry| entry.key == held.key);
        self.sent
            .extend(now.map(|entry| (Held::of(entry), Instant::now())));
        if held.writes == Writes::Ask {
            return;
        }
        // This is no new look at the work, as a key for going there is: if it has changed since the person has read it, they
        // hear so before a yes.
        if let Some(at) = self.next(&held.key, &all.shown) {
            (self.at, self.top) = (at, 0);
            self.chosen = Some(all.shown[at].key.clone());
            self.note = Some(format!("Answered {}. u takes it back.", held.name));
        }
    }

    /// Open the review tool for the chosen entry, or for the one that the person was asked about. What comes of it is a word
    /// for them or another question.
    pub fn review(
        &mut self,
        entries: &[Entry],
        order: Order,
        open: &mut dyn FnMut(&Value, &Order) -> Result<Opened, String>,
    ) {
        let held = match std::mem::take(&mut self.mode) {
            Mode::Pick(held, ..) | Mode::Again(held, ..) | Mode::Compare(held, ..) => held,
            _ => match entries.get(self.at) {
                Some(entry) => Held::of(entry),
                None => return,
            },
        };
        match open(&held.value, &order) {
            Ok(Opened::Comparison(preview)) => self.mode = Mode::Compare(held, preview, 0),
            Err(why) => self.note = Some(why),
            Ok(Opened::Said(text)) => self.note = Some(text),
            Ok(Opened::Parts(parts, why)) => self.mode = Mode::Pick(held, parts, why),
            Ok(Opened::Older(question)) => self.mode = Mode::Again(held, order, question),
            Ok(Opened::NeedsTerminal) => {}
        }
    }

    /// Put what the person has written in their editor in place of the text.
    pub fn take_text(&mut self, written: Result<String, String>) {
        match (written, &mut self.mode) {
            (Ok(text), Mode::Write(_, field)) => *field = Field::new(&text),
            (Err(why), _) => self.note = Some(why),
            _ => {}
        }
    }
}
