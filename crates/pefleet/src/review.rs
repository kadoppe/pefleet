//! `pefleet review`, and the key for the same in `inbox`: opening a goal at a gate, or the change of a parked one, in the
//! review tool of the person. Whoever opens it, the result is that of the person, because only they can finish the review
//! in the tool.

use std::thread;
use std::time::{Duration, Instant};

use pefleet_kernel::cards::Stop;
use pefleet_kernel::event::{INBOX, Stop as Seen};
use pefleet_kernel::review::Look;
use pefleet_kernel::{Event, Goal, Origin, Status};
use serde_json::Value;

use crate::answer::{self, ABOUT, Places, SEND_BACK, WRITTEN};
use crate::engine::{Engine, Failure, complain, say};
use crate::facts::{self, At};
use crate::options::{Done, Options, failure, finish, told};
use crate::reviews::{self, Begun, How, New, Review, Subject, Tool};
use crate::settings::Settings;
use crate::{card, screen, stop};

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
    default_target: Option<String>,
    tool: Tool,
    goal: Goal,
    gate: String,
    since: i64,
    subject: Subject,
    /// Accepting it is the yes, and not approving.
    is_parked: bool,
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
        reviews::begin(
            settings,
            self.at(),
            &self.tool,
            &self.subject,
            self.default_target.clone(),
            again,
        )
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

    fn in_words(&self, settings: &Settings, review: &Review) -> String {
        let shown = &review.record.subject;
        if review.ended(How::Nothing)
            && shown.is_change()
            && reviews::observed_tip(settings, review).as_ref() != Some(&shown.to)
        {
            return format!(
                "Review of {} finished without comments. Cannot confirm it is current. Check inbox before deciding.",
                shown.to
            );
        }
        in_words(review, self.is_parked)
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
    let is_parked = matches!(goal.status(), Status::Park { .. });
    if !matches!(goal.status(), Status::Gate { .. }) && !is_parked {
        return Err(format!("{id} is neither waiting at a gate nor parked"));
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
            subject.ok_or(match look {
                Look::Commits => {
                    format!(
                        "{id} has committed nothing of its own that git can show beside its target"
                    )
                }
                _ => format!("{id} has changed nothing that could be shown{and}"),
            })?
        }
        Some(name) => {
            let mut parts = reviews::parts(settings, goal)?.into_iter();
            let part = parts.find(|part| part.part.as_deref() == Some(name));
            part.ok_or(format!("{id} has no part {name} that is still open"))?
        }
    };
    Ok(Found {
        default_target: goal
            .text("target")
            .filter(|_| which.base.is_none() && which.part.is_none() && subject.is_change())
            .map(String::from),
        tool,
        gate: goal.step_name(),
        goal: goal.clone(),
        since,
        subject,
        is_parked,
    })
}

/// Compare on the first key. Only a second, explicit confirmation can finish the review.
pub fn compare(places: &Places, entry: &Value, seen: &Value) -> Result<Option<Value>, String> {
    let stop = &entry["verdict"];
    let (_, settings) = places
        .queues
        .iter()
        .find(|(home, _)| stop["home"] == **home)
        .ok_or("Unknown queue")?;
    let mut bounded = settings.as_ref().clone();
    bounded.git_limit = bounded.git_limit.min(Duration::from_secs(5));
    let settings = &bounded;
    settings.check_home()?;
    let id = entry["goal"].as_str().ok_or("Unknown goal")?;
    let found = find(settings, id, &Which::default())?;
    let at = found.at();
    let pending = || {
        crate::verdicts::Files::of(&settings.verdicts)
            .waiting(at)
            .is_some()
            || crate::verdicts::pending(&settings.verdicts)
                .iter()
                .any(|(id, stop)| id == at.goal && stop.gate == at.gate && stop.since == at.since)
    };
    if stop["gate"] != found.gate || stop["since"] != found.since || pending() {
        return Err("The gate changed or already has an answer.".into());
    }
    let comparison =
        reviews::comparison::compare(settings, &found.goal, at, entry, found.subject.clone())?;
    if seen.is_null() {
        return Ok(Some(comparison.preview));
    }
    settings.check_home()?;
    if pending() {
        return Err("There is an answer already.".into());
    }
    comparison.finish(settings, at, seen)?;
    Ok(None)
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
    // A parked goal has no verdict to give, until somebody has reviewed it.
    let shown = match entry["verdict"].is_object() {
        true => &entry["verdict"],
        false => &entry["review"]["stop"],
    };
    let queue = places
        .queues
        .iter()
        .find(|(home, _)| shown["home"] == **home);
    let (_, settings) = queue.ok_or("This view does not know its queue.")?;
    let id = entry["goal"].as_str().unwrap_or_default();
    let found = find(settings, id, which)?;
    if shown["gate"] != *found.gate || shown["since"] != found.since {
        let stop = if found.is_parked {
            "parked there"
        } else {
            "at this gate"
        };
        return Err(format!("It is not {stop} any more. Nothing was opened."));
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
            Opened::Said(found.in_words(settings, &found.run_here(settings, new)))
        }
        Begun::New(new) => {
            found.start(settings, new)?;
            Opened::Said(format!("Opening it in {tool} ..."))
        }
    })
}

/// What came of a review that has ended, for the person. The yes to a parked goal accepts it.
fn in_words(review: &Review, is_parked: bool) -> String {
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
            "You have no comments in {tool}. That {} nothing yet: y in inbox or {} {} does.",
            if is_parked { "accepts" } else { "approves" },
            if is_parked { "accept" } else { "approve" },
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
    let (mut back, mut about, mut written) = (None, None, None);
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
            // Only for the processes that send a parked goal back
            SEND_BACK => back = Some(words.value_of(word)?),
            ABOUT => about = Some(words.value_of(word)?),
            WRITTEN => written = Some(words.value_of(word)?),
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
    if let Some(own) = card::worker(engine) {
        return told(format!(
            "this is the session of the worker of {own}, and only the person or whoever looks after the queue opens a review"
        ));
    }
    if let Some(name) = own {
        return wait_for(settings, id, name);
    }
    if let Some(since) = back {
        let since = since.parse().map_err(|_| Failure::Told(USAGE.into()))?;
        return send_back(engine, id, since, about, written);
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
    if found.tool.terminal && !screen::has_terminal() {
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
            complain(&found.in_words(settings, &review));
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
        complain(&found.in_words(settings, &review));
        if !review.ended(How::Comments) && !review.ended(How::Nothing) {
            return Err(Failure::Exit(1));
        }
    }
    Ok(())
}

/// Print the address as soon as there is one. With `waits`, stay until the review has ended. Returns how it is then.
fn follow(settings: &Settings, id: &str, review: Review, waits: bool) -> Result<Review, Failure> {
    let begun = Instant::now();
    let shown = &review.record.subject;
    let mut last = Some(shown.to.clone());
    let mut next = begun;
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
        if waits && shown.is_change() && (Instant::now() >= next || !now.is_open) {
            let tip = reviews::observed_tip(settings, &now);
            if tip != last {
                complain(&format!(
                    "{id}: review shows {}, branch now at {}.",
                    shown.to,
                    tip.as_deref().unwrap_or("an unknown commit")
                ));
                last = tip;
            }
            next = Instant::now() + Duration::from_secs(5);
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
    let (review, is_parked) = match result {
        Ok((goal, tool)) => (
            answer::after_review(settings, new.run(settings, &goal, &tool)),
            matches!(goal.status(), Status::Park { .. }),
        ),
        Err(why) => (reviews::finish(&new.review, How::Broken, &why), false),
    };
    complain(&in_words(&review, is_parked));
    Ok(())
}

/// Send a parked goal back with the comments of the reviews where it is parked, and with what the person has written. The
/// kernel takes it only while the goal is still parked there since then. With `about`, only while its branch is at that
/// commit and no other review of it is open, because the comments have to be about the work as it is.
fn send_back(
    engine: &Engine,
    id: &str,
    since: i64,
    about: Option<&str>,
    written: Option<&str>,
) -> Done {
    let settings = &engine.settings;
    let typed = match written {
        Some(file) => std::fs::read_to_string(file)
            .map_err(|error| Failure::Told(format!("cannot read {file}: {error}")))?,
        None => String::new(),
    };
    let queue = engine.store.read()?;
    let goal = queue.goal(id).ok_or(format!("no such goal: {id}"))?;
    let gate = goal.step_name();
    let at = At {
        goal: id,
        gate: &gate,
        since,
    };
    if !matches!(goal.status(), Status::Park { .. }) || !facts::is_stopped_at(goal, at) {
        return told("The goal is not parked there any more.");
    }
    let all = reviews::of_stop(settings, at);
    if about.is_some() && all.iter().any(|other| other.is_open) {
        return told("Another review of this goal is open.");
    }
    let commented = reviews::with_comments(&all);
    let comments = answer::all_comments(&commented)?;
    let feedback = format!("{}\n\n{comments}", typed.trim());
    let feedback = feedback.trim();
    if feedback.is_empty() {
        return told("Nothing is written yet. Its worker has to know what to change.");
    }
    // Not under the lock, because git can take long. The kernel compares it with the commit of the comments.
    let tip = facts::hear_branch_tip(settings, goal)?;
    if about.is_some_and(|about| about != tip) {
        return told("The work has changed during the review.");
    }
    let to = goal.sent_back_to().and_then(|at| goal.step(at));
    let to = to.ok_or(Failure::Told(
        "There is no work step that could do it again.".into(),
    ))?;
    let source = match about {
        Some(_) => commented
            .first()
            .map_or(INBOX.into(), |it| it.record.tool.clone()),
        None => INBOX.into(),
    };
    let event = Event::Reject {
        goal: id.into(),
        text: feedback.into(),
        to: Some(to.name()),
        by: Origin {
            source,
            via: INBOX.into(),
        },
        stop: Some(Seen {
            gate,
            since: since.into(),
            commit: about.map(String::from),
        }),
        commit: tip,
    };
    let settled = engine.settle(&event, &mut |_| Ok(())).map_err(failure)?;
    finish(engine, engine.follow(settled)).map(drop)
}
