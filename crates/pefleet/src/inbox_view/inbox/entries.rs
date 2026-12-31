//! What the entries of `inbox` say: which there are, in which order, and the whole text of each. Also what is wrong with the
//! queues, and how many need the person. Nothing here knows which entry is chosen.

use serde_json::Value;

use super::super::all::{in_queue, whole_names};
use super::super::full::{AMBER, GREEN, INK, MID, ago};
use super::super::object::{list, number, text as text_of, words};
use super::super::rows::{Row, cut, flow, piece};
use crate::screen::{Style, columns};

/// The fewest columns that the name of a goal keeps behind that of its queue
const LEAST_OF_NAME: usize = 4;
/// After how many seconds without a look the view says how old a queue is
const OLD: i64 = 60;
/// After how many seconds the view says that nobody has read an answer
const UNREAD: i64 = 120;
/// The same for a program that reads the answer itself. It only looks from time to time.
const UNREAD_BY_PROGRAM: i64 = 900;
/// After how many seconds a review tool should have said where it is
const NO_ADDRESS: i64 = 15;
/// For a terminal in which nobody can answer
const LOCKED: &str = "This terminal was opened by an agent, so nothing can be answered here. Open the inbox in one of your own.";
/// Why there is no yes to a goal at a gate for the moment
pub const CHANGED: &str = "The work has changed while you were reading, so look at it again. y works after d for the diff, or after j, k, g or G.";
/// The rank of what was answered. All before it needs the person.
pub const ANSWERED: i64 = 3;
/// The rank of closed reports.
pub const CLOSED: i64 = 4;
/// The ranks of what waits for others, and for its worker. The person has nothing to do there now.
pub const FOR_OTHERS: i64 = 5;
pub const FOR_WORKER: i64 = 6;
/// The rank of the gates at which a person has paused the goal. Nothing goes on there until they end the pause.
pub const PAUSED: i64 = 7;

/// Something that needs the person, or did until a moment ago
#[derive(Clone)]
pub struct Entry<'a> {
    /// What stays the same for as long as it is in the list
    pub key: String,
    /// With the name of its queue, if there are several
    pub name: String,
    /// What comes before the names of other goals of its queue
    pub queue: Option<&'a str>,
    pub value: &'a Value,
    pub rank: i64,
    pub since: Option<i64>,
}

impl Entry<'_> {
    /// A stop can get a different card or a reply from the worker. The card ID leaves out
    /// the person's answers, and two questions can have the same name and second.
    pub fn news(&self) -> String {
        // On undo, the row still shows the time of the answer. Remember the question.
        let since = if self.was_answered() {
            number(&self.value["needs_person"], "since")
                .or_else(|| number(&self.value["card"], "asked_at"))
        } else {
            self.since
        };
        let reply = replies(self.value).next().map(|said| &said["errand"]);
        format!(
            "{} {since:?} {} {} {reply:?}",
            self.key, self.value["needs_person"]["gate"], self.value["id"]
        )
    }

    fn why(&self) -> &str {
        match text_of(self.value, "goal") {
            "" => "card",
            _ => text_of(&self.value["needs_person"], "why"),
        }
    }

    /// One word for the list
    pub fn kind(&self) -> &str {
        if self.value["condition"]["disposition"] == "propose_close" {
            return "close?";
        }
        match (self.rank, self.why()) {
            (FOR_OTHERS, _) => "others",
            (FOR_WORKER, _) => "worker",
            (PAUSED, _) => "paused",
            (_, "gate") if self.is_asked() => "asked…",
            (_, "gate") if self.card_errand().is_some_and(|(is_failed, _)| !is_failed) => "card…",
            (_, "park") if self.value["permission_timeout"] == true => "permTO",
            (_, "park") => "parked",
            (_, why) => why,
        }
    }

    /// Has its worker a question that it has not answered yet?
    fn is_asked(&self) -> bool {
        let question = &self.value["question"];
        let given = &self.value["answered"]["given"];
        given["answer"] == "ask" || (question.is_object() && question["state"] != "failed")
    }

    /// What has become of the card that its worker was asked for, and whether that has failed. Nothing if a card is there
    /// that is right
    fn card_errand(&self) -> Option<(bool, &Value)> {
        let errand = &self.value["card_errand"];
        let has_card = self.value["card"].is_object() && self.value["fit"] != "changed";
        let is_asked = errand.is_object() && !has_card;
        is_asked.then(|| (errand["state"] == "failed", errand))
    }

    /// Does it still wait for the person, and is neither answered nor with somebody else?
    pub fn needs_person(&self) -> bool {
        self.rank < ANSWERED && self.value["condition"]["disposition"] != "propose_close"
    }

    /// Is it in the list because of its answer?
    pub fn was_answered(&self) -> bool {
        (ANSWERED..FOR_OTHERS).contains(&self.rank)
    }

    pub fn waits_elsewhere(&self) -> bool {
        self.rank >= FOR_OTHERS
    }

    /// Has a person paused its goal at the gate?
    pub fn is_paused(&self) -> bool {
        self.value["needs_person"]["paused_since"].is_number()
    }

    /// Can `p` pause its goal there, or end that? Only at a gate, and only one of a queue here.
    pub fn can_pause(&self) -> bool {
        self.why() == "gate" && self.value["verdict"].is_object()
    }

    pub fn title(&self) -> &str {
        text_of(&self.value["card"], "title").trim()
    }

    /// Does this entry offer that key now?
    pub fn offers(&self, key: &str) -> bool {
        self.value["keys"][key] == true
    }

    /// Does a yes or no go to pefleet, and not to an agent?
    pub fn is_for_pefleet(&self) -> bool {
        self.value["verdict"].is_object()
    }

    /// Is it a parked goal that the person has reviewed, so that a yes accepts it and a no sends it back at once?
    pub fn is_parked(&self) -> bool {
        self.value["verdict"]["parked"] == true
    }

    /// Can the person open it in their review tool?
    pub fn can_be_reviewed(&self) -> bool {
        self.value["review"]["offers"] == true
    }

    /// Does a yes open the review that the gate needs, because nobody has finished one of this work?
    pub fn opens_review_first(&self) -> bool {
        self.value["verdict"]["review_first"] == true && self.can_be_reviewed()
    }

    pub fn compares(&self) -> bool {
        self.opens_review_first() && self.value["comparison"].is_object() && !self.offers("back")
    }

    /// Is the person still reviewing it?
    pub fn is_in_review(&self) -> bool {
        list(&self.value["review"], "list")
            .iter()
            .any(|one| one["state"] == "open")
    }

    /// The comments of reviews that go along with a no, in words. Empty if there are none
    pub fn comments(&self) -> &str {
        text_of(&self.value["review"], "waits")
    }

    /// Is it at a gate that is only there for the questions of its worker?
    pub fn asks(&self) -> bool {
        self.value["verdict"]["asks"] == true
    }

    /// What the person says yes or no to, if it is a goal. It is another question once the goal has moved on.
    pub fn stop(&self) -> (&Value, &Value) {
        let needs = &self.value["needs_person"];
        (&needs["gate"], &needs["since"])
    }

    /// The same as text, with the goal
    pub fn visit(&self) -> String {
        format!("{}\n{:?}", self.key, self.stop())
    }

    /// The commit and the other files that a yes at a gate is for. `None` if nobody knows them at the moment
    pub fn work(&self) -> Option<(&Value, &Value)> {
        let work = (&self.value["commit"], &self.value["files"]);
        work.0.is_string().then_some(work)
    }

    /// The commit as a person reads it, or nothing
    pub fn commit(&self) -> &str {
        let commit = text_of(self.value, "commit");
        commit.get(..7).unwrap_or(commit)
    }

    pub fn options(&self) -> Vec<&str> {
        words(&self.value["keys"], "options")
    }

    /// The option that a yes stands for, from 1 on
    pub fn yes_is(&self) -> Option<usize> {
        let number = usize::try_from(number(&self.value["keys"], "yes_is")?).ok()?;
        (1..=self.options().len())
            .contains(&number)
            .then_some(number)
    }

    /// The program that reads the answer itself, so that no agent does
    pub fn program(&self) -> Option<&str> {
        self.value["card"]["to"].as_str()
    }

    /// The name for the list, in this many columns. That of the queue is there as a whole or not at all, because half of
    /// one says nothing. The text of the entry always has it.
    pub fn label(&self, room: usize) -> String {
        let own = text_of(self.value, "name");
        let queue = self.name.strip_suffix(own).unwrap_or_default();
        if queue.is_empty() || columns(queue) + columns(own).min(LEAST_OF_NAME) <= room {
            return cut(&self.name, room);
        }
        cut(&format!("…/{own}"), room)
    }

    fn other(&self, goal: &str) -> String {
        match self.queue {
            Some(queue) => in_queue(queue, goal),
            None => goal.into(),
        }
    }
}

/// Those of all queues, in the order in which the person should look at them. Among equal ones, the oldest is first. What
/// was answered comes after that, the latest first, and at the end what waits for somebody else.
pub fn entries<'a>(objects: &[&'a Value], names: &'a [String]) -> Vec<Entry<'a>> {
    let mut all = Vec::new();
    let mut names = names.iter();
    for object in objects {
        let is_queue = object["queue"].is_object();
        let queue = if is_queue { names.next() } else { None };
        let many = objects.iter().filter(|object| object["queue"].is_object());
        let queue = queue.filter(|_| many.count() > 1).map(String::as_str);
        for value in list(object, "entries") {
            let (name, goal) = (text_of(value, "name"), text_of(value, "goal"));
            let place = match is_queue {
                true => text_of(&object["queue"], "home"),
                false => text_of(value, "place"),
            };
            let shown = match queue {
                Some(queue) => in_queue(queue, name),
                // A goal of a queue that is not here
                None if !is_queue && !goal.is_empty() => {
                    in_queue(text_of(&value["card"], "from"), name)
                }
                None => name.into(),
            };
            all.push(Entry {
                // One name can be there twice: what was closed, or is about an earlier stop, and what is open now
                key: format!(
                    "{place}\n{}\n{name}\n{}\n{}",
                    goal.is_empty(),
                    value["closed_at"],
                    value["moved_on"].is_boolean()
                ),
                name: shown,
                queue,
                value,
                rank: number(value, "rank").unwrap_or(2),
                since: number(value, "since"),
            });
        }
    }
    let place = |entry: &Entry| {
        let since = entry.since;
        let since = if entry.was_answered() {
            since.map(|at| -at)
        } else {
            since
        };
        (entry.rank, since)
    };
    all.sort_by(|one, other| (place(one), &one.key).cmp(&(place(other), &other.key)));
    all
}

/// All entries, divided into what is in the list and what is only counted
pub struct Entries<'a> {
    pub shown: Vec<Entry<'a>>,
    pub hidden: Vec<Entry<'a>>,
}

impl<'a> Entries<'a> {
    /// All of them, whether or not they are shown
    pub fn each(&self) -> impl Iterator<Item = &Entry<'a>> {
        self.shown.iter().chain(&self.hidden)
    }

    /// How many wait for others, how many for their worker, and how many are paused, whether or not they are shown
    pub fn elsewhere(&self) -> (usize, usize, usize) {
        let of_rank = |rank| self.each().filter(|entry| entry.rank == rank).count();
        (of_rank(FOR_OTHERS), of_rank(FOR_WORKER), of_rank(PAUSED))
    }
}

/// The names of the queues, in the order of the objects. Other objects have none.
pub fn queue_names(objects: &[&Value]) -> Vec<String> {
    let queues = objects.iter().copied();
    let queues: Vec<&Value> = queues
        .filter(|object| object["queue"].is_object())
        .collect();
    whole_names(&queues)
}

pub fn inspections(objects: &[&Value], now: i64) -> Vec<String> {
    objects.iter().enumerate().filter_map(|(index,object)| {
        let summary=&object["inspections"];
        let count=number(summary,"count")?;
        let age=ago(now.saturating_sub(number(summary,"at")?));
        let label=queue_label(objects,index);
        Some(format!("{count} idle Building in {label} at last scan ({age} ago) · pefleet issues --project-sync"))
    }).collect()
}

fn queue_label(objects: &[&Value], index: usize) -> String {
    let queue = &objects[index]["queue"];
    let home = text_of(queue, "home");
    let name = text_of(queue, "name");
    let number = index + 1;
    if name.trim().is_empty() || name.contains(['/', '\\']) || name.chars().any(char::is_control) {
        format!("Queue #{number}")
    } else if objects.iter().any(|other| {
        let q = &other["queue"];
        text_of(q, "name") == name && text_of(q, "home") != home
    }) {
        format!("{name} #{number}")
    } else {
        name.to_string()
    }
}

pub struct Recovery {
    pub summary: String,
    pub compact: &'static str,
    pub action: &'static str,
}

/// Unlike whole_names, never expand a repeated project name to its path.
pub fn recoveries(objects: &[&Value]) -> Vec<Recovery> {
    let mut seen = std::collections::BTreeSet::new();
    let mut warnings = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        let collect = "Collect the batch in the original conversation.";
        let check = "Check the owner and pefleet inbox --here.";
        let preserve = "Preserve pending events and check access and version.";
        let (reason, action) = match text_of(object, "recovery") {
            "state" => ("Monitoring state unknown", preserve),
            "cursor" => ("Collection unknown", preserve),
            "overdue" => ("Batch overdue, no receipt", collect),
            "pending" => ("Batch pending, recovery unverified", collect),
            "gap" => ("Monitoring recovery unverified", check),
            "reply" => ("Reply collection unknown", check),
            _ => continue,
        };
        let queue = &object["queue"];
        let home = text_of(queue, "home");
        if home.is_empty() || !seen.insert(home) {
            continue;
        }
        let label = queue_label(objects, index);
        let compact = match text_of(object, "recovery") {
            "overdue" => "Overdue",
            "pending" => "Pending",
            _ => "Unverified",
        };
        warnings.push(Recovery {
            summary: format!("{label}: {reason}"),
            compact,
            action,
        });
    }
    warnings
}

// --- What an entry says -----------------------------------------------------------

/// Rows of text, as they are collected for one entry
struct Pages {
    rows: Vec<Row>,
    width: usize,
}

impl Pages {
    fn put(&mut self, x: usize, text: &str, style: impl Into<Style>) {
        let style = style.into();
        for line in flow(text, self.width.saturating_sub(x)) {
            self.rows.push(vec![piece(x, line, style)]);
        }
    }

    /// What the person must not miss. Only the mark has a color, because yellow is hard to read on white.
    fn warn(&mut self, x: usize, text: &str) {
        let first = self.rows.len();
        self.put(x + 2, text, Style::bold(INK));
        if let Some(row) = self.rows.get_mut(first) {
            row.insert(0, piece(x, "!", Style::bold(AMBER)));
        }
    }

    fn part(&mut self, title: &str, text: &str, style: impl Into<Style>) {
        if text.trim().is_empty() {
            return;
        }
        self.heading(title);
        self.put(2, text, style);
    }

    /// The fields of a card share one block, even on a short screen.
    fn field(&mut self, title: &str, text: &str) {
        if !text.trim().is_empty() {
            self.put(0, title, Style::bold(GREEN));
            self.put(2, text, INK);
        }
    }

    fn slot(&mut self, label: &str, value: &str) {
        if !value.trim().is_empty() {
            self.put(0, &format!("{label} · {value}"), INK);
        }
    }

    fn heading(&mut self, title: &str) {
        self.rows.push(Vec::new());
        self.put(0, title, Style::bold(GREEN));
    }
}

/// Where somebody reads an entry
#[derive(Clone, Copy)]
pub enum Reading<'a> {
    Printed,
    /// In a terminal that an agent has opened
    Locked,
    /// With the answers that this view has taken, and whether the work has changed while the person was reading
    Open(&'a [Value], bool),
}

/// All that there is to read about an entry. `now` is the time for how long it waits.
pub fn pages(entry: &Entry, width: usize, now: i64, reading: Reading) -> Vec<Row> {
    let (value, card) = (entry.value, &entry.value["card"]);
    let mut pages = Pages {
        rows: Vec::new(),
        width,
    };
    let title = match card.is_object() {
        true => entry.title().to_string(),
        false => match text_of(value, "first_line") {
            "" => text_of(value, "name").into(),
            line => format!("{}: {line}", text_of(value, "name")),
        },
    };
    if let Some(status) = value["login_status"].as_str() {
        if let Some(url) = value["login_url"].as_str() {
            pages.put(0, url, INK);
        }
        if value["login_pending"] == true {
            pages.warn(0, status);
            if let Some(command) = value["prepare_login"].as_str() {
                pages.put(0, "Ask the worker to prepare it again:", MID);
                pages.put(0, command, INK);
            }
        } else {
            pages.put(0, status, INK);
        }
    }
    let kept = value["park_follow_up"] == true;
    let condition_only = card["wait_only"] == true;
    if kept {
        pages.put(0, "Park follow-up · No new decision", Style::bold(INK));
    } else if condition_only {
        pages.put(
            0,
            "No decision requested · Check the condition before acting",
            Style::bold(INK),
        );
    } else if value["condition"]["disposition"] == "deferred" {
        pages.put(
            0,
            "Pending decision · No reply needed now",
            Style::bold(INK),
        );
    }
    if kept {
        pages.slot("EARLIER QUESTION", &title);
    } else {
        pages.put(0, &title, Style::bold(INK));
    }
    // Keep the decision and its impact together, ahead of long reviews and evidence.
    // The writer supplies the first line. Never guess sentence boundaries by language.
    let about = text_of(card, "about");
    let evidence = if card["purpose"].is_string() {
        let (opening, rest) = about.split_once('\n').unwrap_or((about, ""));
        pages.slot("PURPOSE", text_of(card, "purpose"));
        pages.field("WHY NOW / EVIDENCE", opening);
        pages.slot("PROGRESS", text_of(card, "progress"));
        pages.slot("OBSTACLE", text_of(card, "obstacle"));
        rest
    } else {
        about
    };
    if condition_only || kept {
        pages.slot("WAITING FOR", text_of(card, "until"));
    }
    if let Some(note) = value["proposal_note"].as_str() {
        pages.warn(0, note);
    }
    if let Some(reason) = value["condition"]["reason"].as_str() {
        pages.put(0, reason, Style::bold(INK));
    }
    pages.put(0, &where_it_is(entry, now), MID);
    if let Some(note) = value["action_note"].as_str() {
        pages.warn(0, note);
    }
    if let Some(program) = value["retry"]["program"].as_str() {
        pages.put(0, &format!("T retries {program} once. No landing."), MID);
    }
    if let Some(target) = value["land"]["program"].as_str() {
        pages.put(
            0,
            &format!("L approves local landing on {target} after review."),
            MID,
        );
    }
    let direct = number(value, "direct").unwrap_or_default();
    if direct > 0 || value["permission_timeout"] == true {
        let held = words(value, "held").join(", ");
        pages.put(
            0,
            &format!("{direct} directly waiting on [{held}]"),
            Style::bold(INK),
        );
    }
    if value["can_return"] == true {
        pages.warn(0, "Automatic permission review timed out. Only after verifying no command can still run, use back-to-gate ID --idle TOKEN with the current request token.");
    }
    put_reviews(&mut pages, entry, now, reading);
    let is_goal = entry.why() != "card";
    if card.is_object() && is_goal {
        let doubt = match text_of(value, "fit") {
            _ if value["no_pr"].is_object() => {
                "Local evidence will be checked again when you answer."
            }
            "now" if value["unchecked"] == true => {
                "git has not answered, so nobody knows whether the work has changed since."
            }
            "now" => "",
            "changed" => "The work has changed since this was written.",
            _ => "Nobody can see here how this goal is now. It may have moved on.",
        };
        if !doubt.is_empty() {
            pages.rows.push(Vec::new());
            pages.warn(0, doubt);
        }
        if let Some((_, errand)) = entry.card_errand() {
            pages.warn(0, &format!("No new card{}", after_no_card(errand, now)));
        }
    }
    let has_changed = matches!(reading, Reading::Open(_, true));
    if has_changed && entry.is_for_pefleet() && value["fit"] != "changed" {
        pages.rows.push(Vec::new());
        pages.warn(0, CHANGED);
    }
    if value["moved_on"] == true {
        pages.rows.push(Vec::new());
        pages.warn(0, "The goal has moved on.");
    }
    if let Some(at) = number(&value["needs_person"], "paused_since") {
        let text = format!(
            "Paused for {}. No watcher runs for it, and no errand is sent. p ends the pause.",
            ago(now - at)
        );
        pages.rows.push(Vec::new());
        pages.warn(0, &text);
    }
    if value["with_is_over"] == true {
        let goal = entry.other(text_of(card, "with"));
        pages.rows.push(Vec::new());
        pages.warn(0, &format!("The goal {goal} is over."));
    }
    if let Some(goal) = card["worker"].as_str() {
        let worker = entry.other(goal);
        let text =
            format!("Written by the worker of {worker}, not by whoever looks after the queue.");
        pages.rows.push(Vec::new());
        pages.warn(0, &text);
    }
    if value["refused"].is_object() {
        put_refused(&mut pages, &value["refused"], now);
    }
    if value["answered"].is_object() {
        put_answer(&mut pages, entry, now, reading);
    }
    if value["operator_reply"] == true
        && let Some(reply) = card["answers"]
            .as_array()
            .and_then(|answers| answers.last())
    {
        // A gate verdict may occupy YOUR ANSWER while a separate text still waits.
        if matches!(
            text_of(&value["answered"], "state"),
            "to_apply" | "applying"
        ) {
            pages.part("REPLY TO THE OPERATOR", &in_short(reply), INK);
        }
        let next = if value["park_follow_up"] == true {
            if entry.waits_elsewhere() {
                "Operator: leave this parked while the condition holds."
            } else {
                "Operator: check the dependency before acting. The goal remains parked."
            }
        } else if reply["taken_at"].is_number() {
            "Operator: check what happened before acting again. The reply was read but the card is still open."
        } else {
            "Operator: read the latest reply. It has not been taken yet."
        };
        pages.put(2, next, MID);
        if value["monitored"] == true
            && reply["taken_at"].is_null()
            && matches!(reading, Reading::Open(_, false))
            && value["fit"] != "changed"
            && value["verdict"]["can_receive"] == true
            && entry.offers("yes")
        {
            pages.put(2, "For gate approval, use y on this entry.", MID);
        }
    }
    let more = words(card, "more");
    pages.part("NEXT MOVE", &next_move(value, now, &more), INK);
    if !has_changed && let Some(command) = value["issue_scope"]["command"].as_str() {
        let url = text_of(&value["issue_scope"], "url");
        let ordinary = if value["keys"]["land"] == true {
            "y or local landing (L)"
        } else {
            "y"
        };
        pages.part("ISSUE SCOPE", &format!(
            "{ordinary} approves this goal only. The mirror target stays Building after completion.\nCheck {url} for remaining work, including earlier slices and children. If evidence is missing, keep approval to this slice.\nOnly if you verified the entire issue, use this command instead for Done after normal completion. Neither choice closes the issue.\n{command}"
        ), INK);
    }
    if card.is_object() {
        pages.rows.push(Vec::new());
        if card["purpose"].is_string() {
            if !evidence.is_empty() {
                pages.put(2, evidence, INK);
            }
        } else {
            pages.field("WHY NOW / EVIDENCE", evidence);
        }
        for (number, target) in (1..).zip(more) {
            if !target.trim().is_empty() {
                pages.put(2, &format!("[{number}] {target}"), MID);
            }
        }
        if condition_only {
            pages.slot(
                "DECISION",
                "None. The operator checks the outcome. The park remains.",
            );
        } else {
            pages.field(
                if kept { "EARLIER CHOICES" } else { "CHOICES" },
                text_of(card, "decide"),
            );
            let options = words(card, "options").into_iter().zip(1..);
            let options: Vec<String> = options.map(|(text, n)| format!("{n}  {text}")).collect();
            pages.field(
                if kept { "EARLIER OPTIONS" } else { "CHOOSE" },
                &options.join("\n"),
            );
            let recommendation = if let Some(n) =
                number(card, "pick").and_then(|n| usize::try_from(n).ok())
                && let Some(label) = n.checked_sub(1).and_then(|i| card["options"][i].as_str())
            {
                format!("{n}  {label} · {}", text_of(card, "recommend"))
            } else {
                text_of(card, "recommend").to_owned()
            };
            pages.field(
                if kept {
                    "EARLIER RECOMMENDATION"
                } else {
                    "RECOMMENDED"
                },
                &recommendation,
            );
            pages.slot("REASON", text_of(card, "reason"));
        }
        pages.slot(
            if kept {
                "PREVIOUSLY BLOCKED"
            } else {
                "WHAT WAITS"
            },
            text_of(card, "waits"),
        );
        pages.field("NOT SURE", text_of(card, "unsure"));
    } else if !entry.waits_elsewhere() {
        pages.part("DECIDE", what_to_do(entry), INK);
        if value["can_have_card"] == true {
            let nobody = match entry.card_errand() {
                Some((_, errand)) => format!("No card{}", after_no_card(errand, now)),
                None => {
                    "No card. Nobody has written what this is about or looked at it for you.".into()
                }
            };
            pages.heading("RECOMMENDED");
            pages.warn(2, &nobody);
        }
        if entry.is_for_pefleet() && matches!(reading, Reading::Locked) {
            pages.rows.push(Vec::new());
            pages.put(0, LOCKED, INK);
        }
    }
    put_talk(&mut pages, value, now);
    let waiting = words(value, "holds_up").into_iter();
    let waiting: Vec<String> = waiting.map(|goal| entry.other(goal)).collect();
    pages.part("WAITING FOR THIS", &waiting.join(", "), INK);
    pages.part("WAITING FOR THIS", text_of(card, "blocks"), INK);
    if card.is_object() {
        if card["purpose"].is_null() && entry.program().is_none() {
            pages.put(0, "Earlier card · Some context may be missing.", MID);
        }
        pages.slot("REPLIES", &reply_forms(entry, reading));
        if !condition_only && !kept {
            put_where(&mut pages, entry, reading);
        }
    } else {
        let mut how = words(value, "commands").join("\n");
        let look = text_of(value, "look");
        if !look.is_empty() {
            how += &format!("\nIts worker: {look}");
        }
        pages.part("HOW", how.trim(), INK);
    }
    pages.rows
}

/// What the person has opened in their review tool, where it is, and what came of it. Nothing if there is none
fn put_reviews(pages: &mut Pages, entry: &Entry, now: i64, reading: Reading) {
    let review = &entry.value["review"];
    let all = list(review, "list");
    let first = &entry.value["verdict"]["review_first"];
    if all.is_empty() && first.is_null() {
        return;
    }
    pages.heading("REVIEW");
    if !first.is_null() {
        let text = match reading {
            Reading::Open(..) if entry.compares() => {
                "y compares the two revisions. r opens the current review."
            }
            Reading::Open(..) if entry.opens_review_first() => {
                "This gate needs a finished review of the work as it is now. y opens it."
            }
            _ => text_of(&entry.value["verdict"], "not_yes"),
        };
        pages.put(2, text, Style::bold(INK));
    }
    for one in all {
        let tool = text_of(one, "tool");
        let part = text_of(one, "part");
        let of_part = match part {
            "" => String::new(),
            part => format!(" of {part}"),
        };
        // What the person can do about it
        let open = |words: &str| match reading {
            Reading::Open(..) => format!("r {words}"),
            _ => {
                let option = if part.is_empty() { "" } else { " --part " };
                let again = if one["state"] == "open" {
                    " --again"
                } else {
                    ""
                };
                let command = text_of(review, "command");
                format!("{command}{option}{part}{again} {words}")
            }
        };
        let lasts = now - number(one, "since").unwrap_or(now);
        let commit = text_of(one, "commit");
        let shown = if commit.is_empty() {
            "the files"
        } else {
            commit
        };
        let older = match (commit, entry.commit()) {
            ("", _) => "The files have changed since.".into(),
            (_, tip) if part.is_empty() && !tip.is_empty() => {
                format!("It is about {commit}, and the work is at {tip}.")
            }
            _ => format!("It is about {commit}, and there is newer work."),
        };
        let has_moved = one["has_moved"] == true;
        match text_of(one, "state") {
            "open" => {
                let address = text_of(one, "address");
                if !address.is_empty() {
                    pages.put(2, address, Style::bold(INK));
                }
                let errors = text_of(one, "errors");
                match text_of(one, "trouble") {
                    "" if !address.is_empty() || one["terminal"] == true => {
                        let text =
                            format!("The review{of_part} is open in {tool} for {}.", ago(lasts));
                        pages.put(2, &text, MID);
                    }
                    "" if lasts < NO_ADDRESS => pages.put(2, &format!("{tool} is starting."), MID),
                    "" => pages.warn(
                        2,
                        &format!(
                            "{tool} runs for {} and has given no address. What it says: {errors}",
                            ago(lasts)
                        ),
                    ),
                    trouble => pages.warn(2, &format!("{trouble}. What it says: {errors}")),
                }
                if has_moved {
                    pages.warn(
                        2,
                        &format!("Review out of date. {older} {}", open("opens it anew.")),
                    );
                } else if one["has_moved"].is_null() && !commit.is_empty() {
                    pages.warn(2, "The current branch tip is unknown.");
                }
            }
            "comments" => {
                let how_much = text_of(one, "how_much");
                pages.put(
                    2,
                    &format!("{how_much}{of_part} ({shown}) wait for you."),
                    Style::bold(INK),
                );
                let key = if entry.asks() { "a" } else { "n" };
                let how = match reading {
                    _ if review["is_answered"] == true => match entry.offers("back") {
                        true => "They are not in your answer. u takes that back.".into(),
                        false => "They are not in your answer.".into(),
                    },
                    _ if entry.value["card"]["wait_only"] == true => {
                        "No verdict requested while waiting.".into()
                    }
                    Reading::Open(..) => format!("{key} sends them to the worker."),
                    _ => "They go to the worker with a no in pefleet inbox.".into(),
                };
                let why = text_of(one, "why");
                let between = if why.is_empty() { "" } else { " " };
                pages.put(2, &format!("{why}{between}{how}"), MID);
            }
            "nothing" => {
                let text = format!(
                    "You have finished the review{of_part} of {shown} in {tool}, without a comment."
                );
                // Not while nobody knows whether this is still the work.
                let is_now = one["has_moved"] == false;
                let can_approve = part.is_empty() && is_now && entry.offers("yes");
                let ask = match (&reading, can_approve) {
                    (Reading::Open(..), true) if entry.asks() => " Take the recommendations? y",
                    (Reading::Open(..), true) if entry.is_parked() => " Accept it? y",
                    (Reading::Open(..), true) => " Approve it? y",
                    _ => "",
                };
                pages.put(2, &format!("{text}{ask}"), Style::bold(INK));
                if has_moved {
                    pages.warn(2, &format!("{older} {}", open("opens it anew.")));
                }
            }
            _ => {
                let why = text_of(one, "why").trim_end_matches('.');
                let text = format!(
                    "The review{of_part} in {tool} has ended without a result: {why}. {}",
                    open("opens it again.")
                );
                pages.warn(2, &text);
            }
        }
    }
}

/// What an answer says, whoever it is for
fn in_short(given: &Value) -> String {
    let text = text_of(given, "text");
    match (text_of(given, "answer"), number(given, "option")) {
        ("option", Some(n)) => format!("{n}  {text}"),
        ("text", _) if given["review"].is_string() => {
            let between = if text.is_empty() { "" } else { "\n" };
            format!("{text}{between}With {}", text_of(given, "review"))
        }
        ("text" | "ask", _) => text.into(),
        (answer, _) if given["review"].is_string() => {
            let between = if text.is_empty() { "" } else { ": " };
            format!("{answer}, with {}{between}{text}", text_of(given, "review"))
        }
        (answer, _) if text.is_empty() => answer.into(),
        (answer, _) => format!("{answer}: {text}"),
    }
}

/// The latest first. The worker can still change what it says on the current errand.
fn replies(value: &Value) -> impl Iterator<Item = &Value> {
    let current = &value["question"]["errand"];
    list(value, "talk")
        .iter()
        .rev()
        .filter(move |said| !current.is_string() || said["errand"] != *current)
}

/// What the worker was asked at this gate. It speaks for itself here, as in a card that it has written.
fn put_talk(pages: &mut Pages, value: &Value, now: i64) {
    let question = &value["question"];
    let mut said = replies(value).peekable();
    if !question.is_object() && said.peek().is_none() {
        return;
    }
    pages.heading("YOU ASKED");
    let mut is_first = true;
    let mut ask = |pages: &mut Pages, text: &str| {
        if !is_first {
            pages.rows.push(Vec::new());
        }
        is_first = false;
        pages.put(2, text, INK);
    };
    if question.is_object() {
        ask(pages, text_of(question, "text"));
        let lasts = number(question, "since").map_or("a moment".into(), |since| ago(now - since));
        let why = text_of(question, "why");
        match (text_of(question, "state"), text_of(question, "start")) {
            ("failed", _) => pages.warn(2, &format!("No answer: {why}")),
            ("asked", "") => pages.put(
                2,
                &format!("{lasts} ago. Its worker gets it as soon as it is free and there is room for an errand."),
                MID,
            ),
            ("asked", start) => pages.warn(
                2,
                &format!("{lasts} ago, but no daemon is running. Start one: {start}"),
            ),
            ("starting", _) => pages.put(2, "A new worker is starting to answer it.", MID),
            _ => pages.put(
                2,
                &format!("Its worker has been answering it for {lasts}."),
                MID,
            ),
        }
    }
    for said in said {
        ask(pages, text_of(said, "question"));
        let lasts = ago(now - number(said, "answered_at").unwrap_or(now));
        pages.put(2, &format!("Its worker said {lasts} ago:"), MID);
        pages.put(4, text_of(said, "answer"), INK);
    }
}

/// A yes or no at this gate that pefleet has not applied
fn put_refused(pages: &mut Pages, refused: &Value, now: i64) {
    let given = &refused["given"];
    let title = match text_of(given, "answer") {
        "ask" => "THIS QUESTION WAS NOT ASKED",
        _ => "THIS ANSWER DID NOT COUNT",
    };
    pages.part(title, &in_short(given), INK);
    let at = ago(now - number(given, "at").unwrap_or(now));
    pages.warn(2, &format!("{at} ago: {}", text_of(refused, "why")));
}

/// What is known about who has the next move, since when, and where. Empty if nobody has said it
fn next_move(value: &Value, now: i64, more: &[&str]) -> String {
    let next = &value["next"];
    let mut text = text_of(next, "text").to_string();
    if let Some(since) = number(next, "since") {
        text += &format!(", for {}", ago(now - since));
    }
    let url = text_of(next, "url");
    if !url.is_empty() && !more.contains(&url) {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(url);
    }
    text
}

/// What the person has answered, and what has become of it
fn put_answer(pages: &mut Pages, entry: &Entry, now: i64, reading: Reading) {
    let answered = &entry.value["answered"];
    let given = &answered["given"];
    let before = |value: &Value| ago(now - value.as_i64().unwrap_or(now));
    let title = match text_of(given, "answer") {
        "ask" => "YOUR QUESTION FOR ITS WORKER",
        _ => "YOUR ANSWER",
    };
    pages.part(title, &in_short(given), INK);
    let at = before(&given["at"]);
    let from = text_of(&entry.value["card"], "from");
    let can_take_back = matches!(reading, Reading::Open(..)) && entry.offers("back");
    let is_old = now - number(given, "at").unwrap_or(now) >= UNREAD;
    let (state, is_bad) = match text_of(answered, "state") {
        "to_apply" | "applying" if answered["start"].is_string() => {
            let start = text_of(answered, "start");
            let text = format!("No daemon is running, so nobody applies this: {start}");
            (text, true)
        }
        "to_apply" | "applying" if is_old => {
            let text = format!(
                "Not applied for {at}. A round waits for checks, and a yes waits for an errand of the worker. If it is neither, look into pefleet.log."
            );
            (text, true)
        }
        "to_apply" => (format!("{at} ago. The next round applies it."), false),
        "applying" => (format!("{at} ago. pefleet is applying it."), false),
        "waiting" if entry.program().is_some() => {
            let waits = now - number(given, "at").unwrap_or(now);
            waits_for_program(entry, waits, can_take_back)
        }
        "waiting" if is_old => (
            format!(
                "Nobody has read this for {at}. Is the session \"{from}\" still running? A new one starts with: pefleet orchestrate"
            ),
            true,
        ),
        "waiting" => (format!("{at} ago. Not read yet."), false),
        "taken" => {
            let read = before(&answered["taken_at"]);
            (format!("{at} ago. Read {read} ago."), false)
        }
        "forgotten" => {
            let read = before(&answered["taken_at"]);
            (
                format!("Read {read} ago, and nobody has said what came of it."),
                true,
            )
        }
        _ if given.is_object() => (format!("{at} ago."), false),
        _ => (String::new(), false),
    };
    match is_bad {
        true => pages.warn(2, &state),
        false => pages.put(2, &state, MID),
    }
    let is_own = match reading {
        // That was in the review tool of this person.
        Reading::Open(..) if given["tool"].is_string() => true,
        Reading::Open(own, _) => own.contains(given),
        // There is nothing to compare it with.
        _ => true,
    };
    if !is_own && given.is_object() {
        let via = text_of(given, "via");
        let via = match via {
            "" => String::new(),
            via => format!(" ({via})"),
        };
        let text = format!("Answered in another inbox{via}. Not here.");
        pages.warn(2, &text);
    }
    pages.part("WHAT CAME OF IT", text_of(answered, "report"), INK);
}

/// What to expect of the program that reads an answer, and whether something is wrong with that
fn waits_for_program(entry: &Entry, waits: i64, can_take_back: bool) -> (String, bool) {
    let program = entry.program().unwrap_or_default();
    let reader = &entry.value["reader"];
    let back = if can_take_back {
        " u takes it back until then."
    } else {
        ""
    };
    if entry.value["with_is_gone"] == true {
        let text =
            format!("Not read yet, and {program} may never read it, because its goal is gone.");
        let back = if can_take_back {
            " u takes it back."
        } else {
            ""
        };
        return (text + back, true);
    }
    let start = text_of(reader, "start");
    if !start.is_empty() {
        let text = format!("Nobody reads this: no daemon is running. Start it with: {start}");
        return (text, true);
    }
    let every = number(reader, "every");
    if waits >= UNREAD_BY_PROGRAM.max(every.unwrap_or(0).saturating_mul(3)) {
        let doubt = match text_of(&entry.value["card"], "with") {
            "" => format!("Does {program} still run?"),
            goal => format!("Does {} have its worker?", entry.other(goal)),
        };
        return (
            format!("Nobody has read this for {}. {doubt}", ago(waits)),
            true,
        );
    }
    let when = match every {
        Some(secs) => format!("{program} reads this within about {}.", ago(secs)),
        None => format!("{program} reads this itself."),
    };
    (when + back, false)
}

/// The last lines about a card: where the person can answer it
/// Describe the same live actions as the keys, including replies that are not verdicts.
fn reply_forms(entry: &Entry, reading: Reading) -> String {
    if matches!(reading, Reading::Locked) {
        return "Read only".into();
    }
    let v = entry.value;
    let verdict = &v["verdict"];
    let mut forms = Vec::new();
    if !entry.options().is_empty() {
        forms.push(format!("option 1–{}", entry.options().len()));
        if let Some(n) = entry.yes_is() {
            forms.push(format!("yes selects {n}"));
        }
    }
    if entry.opens_review_first() && !entry.offers("back") {
        forms.push("y opens review first".into());
    }
    if entry.is_for_pefleet() {
        if verdict["can_receive"] == false {
            forms.push("gate verdict unavailable now".into());
        } else {
            if entry.offers("yes") && !matches!(reading, Reading::Open(_, true)) {
                forms.push(
                    if entry.is_parked() {
                        "yes accepts reviewed work"
                    } else {
                        "yes (pefleet verdict)"
                    }
                    .into(),
                );
            }
            if entry.offers("no") {
                forms.push(format!("no returns to {}", text_of(verdict, "back_to")));
            }
        }
    } else {
        for key in ["yes", "no"] {
            if entry.offers(key) {
                forms.push(key.into());
            }
        }
    }
    if entry.offers("text") && !(verdict["asks"] == true && verdict["can_receive"] == false) {
        forms.push(
            if verdict["asks"] == true {
                "free text sends answers back to the worker"
            } else if entry.program().is_some() {
                "free text to program"
            } else if v["park_follow_up"] == true {
                "free text to correct the reply"
            } else {
                "free text to operator"
            }
            .into(),
        );
    }
    if entry.offers("back") {
        forms.push("take back".into());
    }
    if forms.is_empty() {
        return "None available now".into();
    }
    if entry.why() == "park" && !entry.is_parked() {
        forms.push("operator reads replies, park stays in place".into());
    }
    forms.join(" · ")
}

fn put_where(pages: &mut Pages, entry: &Entry, reading: Reading) {
    if entry.value["closed_at"].is_i64() {
        return;
    }
    let (from, name) = (
        text_of(&entry.value["card"], "from"),
        text_of(entry.value, "name"),
    );
    let chat = format!("in the chat of \"{from}\": {name}");
    let offers_choice = entry.offers("yes") || entry.offers("no") || !entry.options().is_empty();
    let is_gate = entry.why() == "gate";
    if is_gate {
        let how = words(entry.value, "commands").join("\n");
        pages.part("HOW", &how, INK);
    }
    pages.rows.push(Vec::new());
    let text = match reading {
        _ if entry.value["no_pr"].is_object() => {
            "Only a person in pefleet inbox can answer this proposal.".into()
        }
        _ if entry.program().is_some() => {
            let program = entry.program().unwrap_or_default();
            let acts = format!("{program} acts on your answer. No agent reads it before.");
            match reading {
                Reading::Printed => format!("Answer in pefleet inbox. {acts}"),
                _ => acts,
            }
        }
        Reading::Open(..) if offers_choice => format!("Answer here, or {chat}"),
        Reading::Open(..) if is_gate && !entry.offers("back") => {
            format!("Or say yes or no {chat}")
        }
        Reading::Open(..) if entry.value["keys"].is_object() => return,
        _ => format!("Answer {chat}"),
    };
    pages.put(0, &text, INK);
    if matches!(reading, Reading::Locked) {
        pages.put(0, LOCKED, INK);
    }
}

/// How it goes on with the card that the worker was asked for, after the words "No card"
fn after_no_card(errand: &Value, now: i64) -> String {
    let lasts = number(errand, "since").map_or("a moment".into(), |since| ago(now - since));
    match text_of(errand, "state") {
        "failed" => format!(
            ". The worker was asked for one, but: {}",
            text_of(errand, "why")
        ),
        "asked" => match text_of(errand, "start") {
            "" => format!(
                " yet. It was asked for {lasts} ago, and is written as soon as there is room for an errand."
            ),
            start => format!(
                " yet. It was asked for {lasts} ago, but no daemon is running. Start one: {start}"
            ),
        },
        "starting" => " yet. A new worker is starting for it.".into(),
        _ => format!(" yet. The worker has been writing it for {lasts}."),
    }
}

/// For an entry without a card
fn what_to_do<'a>(entry: &'a Entry) -> &'a str {
    match (entry.why(), text_of(&entry.value["needs_person"], "text")) {
        ("dialog", _) => "Its worker asks something in its terminal. Answer it there.",
        ("gate", "") => "May this goal pass its gate?",
        (_, "") => "pefleet does not know more about it.",
        (_, text) => text,
    }
}

/// The line below the title
fn where_it_is(entry: &Entry, now: i64) -> String {
    let needs = &entry.value["needs_person"];
    let lasts = entry.since.map(|since| ago(now - since));
    let lasts = |word: &str| match &lasts {
        Some(lasts) => format!("{word} for {lasts}"),
        None => word.into(),
    };
    let how = match entry.why() {
        _ if entry.value["closed_at"].is_i64() => "done".into(),
        _ if entry.rank == 3 => "answered".into(),
        "card" => lasts("open"),
        "gate" => {
            let quick = match needs["quick_decision"] == true {
                true => ", a quick decision",
                false => "",
            };
            lasts(&format!("at {}", text_of(needs, "gate"))) + quick
        }
        "park" => lasts("parked"),
        "ready" => format!("{}, meets its conditions by now", lasts("parked")),
        "dialog" => lasts("at a dialog"),
        "watch" if needs["broken"] == true => "a watcher could not do its work".into(),
        "watch" => "a watcher has found something".into(),
        _ => "a check does not end".into(),
    };
    let theme = entry.value["theme"].as_str();
    let theme = theme.map(|theme| format!(" · theme {theme}"));
    let card = &entry.value["card"];
    let by = card.is_object().then(|| {
        let session = if card["by"].is_null() {
            ""
        } else {
            "the session "
        };
        format!(" · by {session}\"{}\"", text_of(card, "from"))
    });
    let with = card["with"].as_str();
    let with = with.map(|goal| format!(" · {}", entry.other(goal)));
    let commit = match entry.commit() {
        "" => String::new(),
        commit => format!(" · {commit}"),
    };
    format!(
        "{}{}{} · {how}{commit}{}",
        entry.name,
        theme.unwrap_or_default(),
        with.unwrap_or_default(),
        by.unwrap_or_default()
    )
}

/// What is wrong with the queues, as far as that keeps something away from the person
pub fn problems(objects: &[&Value], names: &[String], now: i64) -> Vec<(String, bool)> {
    let queues = objects.iter().filter(|object| object["queue"].is_object());
    let problems = queues.zip(names).flat_map(|(object, name)| {
        let age = now - number(object, "as_of").unwrap_or(now);
        let problem = match object["queue"]["problem"].as_str() {
            Some(why) => Some((format!("{name}: {why}"), true)),
            None if age > OLD => Some((format!("{name}: as it was {} ago", ago(age)), false)),
            None if object["no_daemon"] == true => {
                Some((format!("{name}: no daemon is running"), false))
            }
            None => None,
        };
        // Why what is hidden could need the person all the same
        let doubt = object["follower"].as_str();
        let doubt = doubt.map(|why| (format!("{name}: {why}"), false));
        problem.into_iter().chain(doubt)
    });
    let mut problems: Vec<_> = problems.collect();
    // There is not room for all of them, and behind these are goals that nobody sees.
    problems.sort_by_key(|(_, is_bad)| !is_bad);
    problems
}

/// How many need the person, and how many wait for somebody else. With less than `room` columns, it says less.
pub fn how_many(
    entries: &Entries,
    problems: &[(String, bool)],
    shows_all: bool,
    room: usize,
) -> String {
    let need = how_many_need(&entries.shown, problems);
    let (others, workers, paused) = entries.elsewhere();
    let all = others + workers + paused;
    if all == 0 {
        return need;
    }
    let wait = |count| if count == 1 { "waits" } else { "wait" };
    let worker = if workers == 1 { "a worker" } else { "workers" };
    let mut why = match (others, workers) {
        (0, 0) => String::new(),
        (_, 0) => format!("{others} {} for others", wait(others)),
        (0, _) => format!("{workers} {} for {worker}", wait(workers)),
        _ => format!(
            "{others} {} for others, {workers} for {worker}",
            wait(others)
        ),
    };
    if paused > 0 {
        let sep = if why.is_empty() { "" } else { ", " };
        why += &format!("{sep}{paused} paused");
    }
    let word = if shows_all { "not yours" } else { "hidden" };
    let short = need.split(',').next().unwrap_or_default();
    let forms = [
        format!("{need} · {word}: {why}"),
        format!("{short} · {word}: {why}"),
        format!("{short} · {all} {word}"),
        format!("{short} +{all}"),
    ];
    let mut forms = forms.into_iter();
    let fits = forms.find(|form| columns(form) <= room);
    fits.unwrap_or_else(|| format!("{all} {word}"))
}

fn how_many_need(entries: &[Entry], problems: &[(String, bool)]) -> String {
    let of_rank = |rank| entries.iter().filter(|entry| entry.rank == rank).count();
    // What was answered does not need the person any more.
    let all = entries.iter().filter(|entry| entry.needs_person()).count();
    match (all, of_rank(0), of_rank(1)) {
        (0, ..) if problems.iter().any(|(_, is_bad)| *is_bad) => "not all is known".into(),
        (0, ..) => "nothing needs you".into(),
        (1, 0, 0) => "1 needs you".into(),
        (1, 0, _) => "1 needs you, and goes first".into(),
        (1, ..) => "1 needs you, a quick decision".into(),
        (all, 0, 0) => format!("{all} need you"),
        (all, 0, first) => format!("{all} need you, {first} first"),
        (all, quick, 0) => format!("{all} need you, {quick} quick"),
        (all, quick, first) => format!("{all} need you, {quick} quick, {first} first"),
    }
}
