//! `pefleet review`, and the key for the same in `inbox`: opening a goal at a gate in the review tool of the person. Whoever
//! opens it, the result is that of the person, because only they can finish the review in the tool.

use std::thread;
use std::time::{Duration, Instant};

use pefleet_kernel::cards::Stop;
use pefleet_kernel::review::Look;
use pefleet_kernel::{Goal, Status};
use serde_json::Value;

use crate::answer::{self, Places};
use crate::engine::{Engine, Failure, complain, say};
use crate::facts::At;
use crate::options::{Done, Options, told};
use crate::reviews::{self, Begun, How, New, Review, Subject, Tool};
use crate::settings::Settings;
use crate::{card, stop, top};

const USAGE: &str = "usage: review <id> [--part NAME] [--base REF] [--again] [--wait] | review <id> --end [--part NAME]";
/// How long the command waits for the address
const PATIENCE: Duration = Duration::from_secs(15);
const PAUSE: Duration = Duration::from_millis(100);

/// What somebody wants to review
#[derive(Clone, Copy, Default)]
pub struct Which<'a> {
    /// The part of a split goal. `None` is the whole change
    pub part: Option<&'a str>,
    /// Compare with this, and not with the branch that the goal is meant for.
    pub base: Option<&'a str>,
    /// End the one that is open first.
    pub again: bool,
}

/// What has come of the key in `inbox`
pub enum Opened {
    /// For the person
    Said(String),
    /// It was split into these, and nothing is open yet. The text is why they may not be all.
    Parts(Vec<String>, Option<String>),
    /// The one that is open shows something else. This is what to ask the person.
    Older(String),
    /// The tool needs the terminal. Nothing was started.
    NeedsTerminal,
}

/// What to show, and where the goal is
struct Found {
    tool: Tool,
    goal: Goal,
    gate: String,
    since: i64,
    subject: Subject,
}

impl Found {
    fn at(&self) -> At<'_> {
        At {
            goal: self.goal.id(),
            gate: &self.gate,
            since: self.since,
        }
    }

    fn begin(&self, settings: &Settings, again: bool) -> Result<Begun, String> {
        reviews::begin(settings, self.at(), &self.tool, &self.subject, again)
    }

    /// Let another process wait for the tool.
    fn start(&self, settings: &Settings, new: New) -> Result<Review, String> {
        let name = new.review.dir.file_name().unwrap_or_default();
        let name = name.to_string_lossy().into_owned();
        new.in_background(settings, &["review", self.goal.id(), "--run", &name])
    }

    /// Run the tool on the terminal, and send what came of it.
    fn run_here(&self, settings: &Settings, new: New) -> Review {
        answer::after_review(settings, new.run(settings, &self.goal, &self.tool))
    }

    /// For a question about a review that shows something else
    fn older(&self, open: &Review) -> String {
        let (shown, asked) = (&open.record.subject, &self.subject);
        match asked.is_change() {
            true if shown.to == asked.to => format!(
                "compares with {}, and not with {}",
                first_seven(&shown.from),
                first_seven(&asked.from)
            ),
            true => format!(
                "shows {}, and the work is at {}",
                open.record.subject.short(),
                self.subject.short()
            ),
            false => "shows the files as they were before".into(),
        }
    }
}

fn first_seven(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// Fails with what is in the way, for a person.
fn find(settings: &Settings, id: &str, which: &Which) -> Result<Found, String> {
    let tool = reviews::tool(settings)?;
    let queue = settings.store().read()?;
    let goal = queue.goal(id).ok_or(format!("no such goal: {id}"))?;
    if !matches!(goal.status(), Status::Gate { .. }) {
        return Err(format!("{id} is not waiting at a gate"));
    }
    let since = Stop::of(goal).and_then(|stop| stop.since);
    let since = since.ok_or(format!("nobody knows since when {id} waits"))?;
    let subject = match which.part {
        None => {
            // Whoever asks for it gets it also at a gate that does not offer it.
            let look = goal.wants_look().unwrap_or(Look::Change);
            let subject = reviews::subject(settings, goal, look, which.base)?;
            let and = match goal.needs_review(&settings.kernel) {
                true => ", so approve opens its gate without a review",
                false => "",
            };
            subject.ok_or(format!("{id} has changed nothing that could be shown{and}"))?
        }
        Some(name) => {
            let mut parts = reviews::parts(settings, goal)?.into_iter();
            let part = parts.find(|part| part.part.as_deref() == Some(name));
            part.ok_or(format!("{id} has no part {name} that is still open"))?
        }
    };
    Ok(Found {
        tool,
        gate: goal.step_name(),
        goal: goal.clone(),
        since,
        subject,
    })
}

// --- The key in `inbox` ---------------------------------------------------------------

/// Open a review of this entry, as far as it goes without the person. `on_terminal` says that the tool can have the terminal.
/// With `asks`, a split goal leads to a question first.
pub fn open(
    places: &Places,
    entry: &Value,
    which: &Which,
    asks: bool,
    on_terminal: bool,
) -> Result<Opened, String> {
    let shown = &entry["verdict"];
    let queue = places
        .queues
        .iter()
        .find(|(home, _)| shown["home"] == **home);
    let (_, settings) = queue.ok_or("This view does not know its queue.")?;
    let id = entry["goal"].as_str().unwrap_or_default();
    let found = find(settings, id, which)?;
    if shown["gate"] != *found.gate || shown["since"] != found.since {
        return Err("It is not at this gate any more. Nothing was opened.".into());
    }
    if asks && found.subject.is_change() {
        let (parts, trouble) = match reviews::parts(settings, &found.goal) {
            Ok(parts) => (parts, None),
            Err(why) => (Vec::new(), Some(why)),
        };
        if parts.len() > 1 || trouble.is_some() {
            let names = parts.into_iter().filter_map(|part| part.part);
            return Ok(Opened::Parts(names.collect(), trouble));
        }
    }
    if found.tool.terminal && !on_terminal {
        // This one must not begin before it has the terminal, so this only looks.
        return Ok(match reviews::open(settings, found.at(), &found.subject) {
            None => Opened::NeedsTerminal,
            Some(_) => Opened::Said(format!(
                "{} is open in another terminal already.",
                found.tool.name
            )),
        });
    }
    let tool = &found.tool.name;
    Ok(match found.begin(settings, which.again)? {
        Begun::Older(open) => Opened::Older(format!(
            "The open review {}. End it and open another one? Comments that you have not finished there do not come along.",
            found.older(&open)
        )),
        Begun::Open(open) => Opened::Said(match open.address()? {
            Some(address) => format!("It is open in {tool}: {address}"),
            None => format!("{tool} is starting."),
        }),
        Begun::New(new) if found.tool.terminal => {
            Opened::Said(in_words(&found.run_here(settings, new)))
        }
        Begun::New(new) => {
            found.start(settings, new)?;
            Opened::Said(format!("Opening it in {tool} ..."))
        }
    })
}

/// What came of a review that has ended, for the person
fn in_words(review: &Review) -> String {
    let tool = &review.record.tool;
    let Some(ended) = &review.record.ended else {
        return format!("The review in {tool} is open.");
    };
    let why = ended.why.trim_end_matches('.');
    match ended.how {
        How::Comments if why.is_empty() => {
            format!("Sent back with {}.", reviews::how_much(&[review]))
        }
        How::Comments => format!("{} wait for your no. {why}.", reviews::how_much(&[review])),
        How::Nothing => format!(
            "You have no comments in {tool}. That approves nothing yet: y in inbox or approve {} does.",
            review.record.goal
        ),
        How::Broken => format!("{tool} has ended without a result: {why}."),
        How::Left => format!("The review in {tool} was ended: {why}."),
    }
}

// --- The command ----------------------------------------------------------------------

pub fn run(engine: &Engine, words: &[&str]) -> Done {
    let (mut id, mut which) = (None, Which::default());
    let (mut waits, mut ends, mut own) = (false, false, None);
    let mut words = Options::of(words, USAGE);
    while let Some(word) = words.pop() {
        match word {
            "--part" => which.part = Some(words.value_of(word)?),
            "--base" => which.base = Some(words.value_of(word)?),
            "--again" => which.again = words.flag(word)?,
            "--wait" => waits = words.flag(word)?,
            "--end" => ends = words.flag(word)?,
            // Only for the process that this starts
            "--run" => own = Some(words.value_of(word)?),
            _ if word.starts_with('-') => return words.unknown(word),
            "" => return told(USAGE),
            _ if id.is_some() => return told(USAGE),
            _ => id = Some(word),
        }
    }
    let Some(id) = id else {
        return told(USAGE);
    };
    let settings = &engine.settings;
    if let Some(own) = engine.asker().and_then(|me| card::worker(engine, &me)) {
        return told(format!(
            "this is the session of the worker of {own}, and only the person or whoever looks after the queue opens a review"
        ));
    }
    if let Some(name) = own {
        return wait_for(settings, id, name);
    }
    if ends {
        if which.base.is_some() || which.again || waits {
            return told(USAGE);
        }
        return end(settings, id, which.part);
    }
    if which.base.is_some() && which.part.is_some() {
        return told("a part knows itself what it builds on, so --base does not go with --part");
    }
    let found = find(settings, id, &which)?;
    let tool = &found.tool.name;
    if found.tool.terminal && !top::has_terminal() {
        return told(format!("{tool} needs a terminal. Call this in one"));
    }
    if found.tool.terminal && engine.is_of_agent() {
        return told(format!(
            "{tool} needs a terminal of the person, and this one was opened by an agent"
        ));
    }
    if which.part.is_none() && found.subject.is_change() {
        match reviews::parts(settings, &found.goal) {
            Ok(parts) if parts.len() > 1 => {
                let names = parts.iter().filter_map(|part| part.part.as_deref());
                let names: Vec<&str> = names.collect();
                complain(&format!(
                    "{id} is split. This is the whole change. For one of its parts, add --part: {}",
                    names.join(", ")
                ));
            }
            Ok(_) => {}
            Err(why) => complain(&format!("pefleet: {why}")),
        }
    }
    let review = match found.begin(settings, which.again)? {
        Begun::New(new) if found.tool.terminal => {
            // Ctrl-C there is for the tool.
            let _deaf = stop::Deaf::to_keys();
            let review = found.run_here(settings, new);
            complain(&in_words(&review));
            return Ok(());
        }
        Begun::New(new) => found.start(settings, new)?,
        Begun::Open(open) => open,
        Begun::Older(open) => {
            complain(&format!(
                "The open review {}. To end it and open another: {}",
                found.older(&open),
                settings.command(&format!("review {id} --again"))
            ));
            open
        }
    };
    if found.tool.terminal {
        return told(format!("{tool} is open in another terminal already"));
    }
    let review = follow(settings, id, review, waits)?;
    if !review.is_open {
        complain(&in_words(&review));
        if !review.ended(How::Comments) && !review.ended(How::Nothing) {
            return Err(Failure::Exit(1));
        }
    }
    Ok(())
}

/// Print the address as soon as there is one. With `waits`, stay until the review has ended. Returns how it is then.
fn follow(settings: &Settings, id: &str, review: Review, waits: bool) -> Result<Review, Failure> {
    let begun = Instant::now();
    let mut has_address = false;
    loop {
        let now = reviews::of_goal(settings, id).into_iter();
        let Some(now) = now.into_iter().find(|other| other.dir == review.dir) else {
            return told("the goal is gone");
        };
        if !has_address && let Some(address) = now.address()? {
            say(&address);
            has_address = true;
        }
        if !now.is_open || (has_address && !waits) {
            return Ok(now);
        }
        if !has_address && !waits && begun.elapsed() > PATIENCE {
            return told(format!(
                "{} runs, but has given no address. What it says: {}",
                now.record.tool,
                now.errors().display()
            ));
        }
        if settings.stopped() {
            return Err(Failure::Exit(stop::exit_code()));
        }
        thread::sleep(PAUSE);
    }
}

fn end(settings: &Settings, id: &str, part: Option<&str>) -> Done {
    let mut open = reviews::of_goal(settings, id);
    open.retain(|review| {
        review.is_open && (part.is_none() || review.record.subject.part.as_deref() == part)
    });
    if open.is_empty() {
        return told(format!("no review of {id} is open"));
    }
    for review in &open {
        review.end()?;
        say(&format!(
            "ended the review of {} in {}",
            review.record.subject.in_words(),
            review.record.tool
        ));
    }
    Ok(())
}

/// What the process does that was started for one review. Its output goes to a file next to the record.
fn wait_for(settings: &Settings, id: &str, name: &str) -> Done {
    let new = reviews::taken_over(settings, id, name)?;
    let result = settings.store().read().and_then(|queue| {
        let goal = queue.goal(id).ok_or("the goal is gone")?;
        Ok((goal.clone(), reviews::tool(settings)?))
    });
    let review = match result {
        Ok((goal, tool)) => answer::after_review(settings, new.run(settings, &goal, &tool)),
        Err(why) => reviews::finish(&new.review, How::Broken, &why),
    };
    complain(&in_words(&review));
    Ok(())
}
