//! Reviews of goals at a gate, or of parked ones, in the tool that the person has chosen. The tool is an extension that runs for as long as the
//! review does. It gets two commits or some files, and answers with the comments. It knows nothing of gates and verdicts,
//! and this knows no tool.
//!
//! A process of its own waits for the tool, so `inbox` can be closed meanwhile, and a round waits for nothing. What others
//! know of a review is in its directory: a record, and a file that this process holds for as long as it lives.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{self, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use pefleet_kernel::cards::Stop;
use pefleet_kernel::review::{Change, Finished, Look, Missing, Part, Reviews, State};
use pefleet_kernel::{Goal, Time};
use serde::{Deserialize, Serialize};
use serde_json::{Deserializer, Value};

use crate::drivers::git::{Repo, is_full};
use crate::drivers::program::End;
use crate::engine::now;
use crate::extension::{self, Places};
use crate::facts::{At, is_stopped_at};
use crate::flock::{flock, hold, is_held};
use crate::scratch::Scratch;
use crate::settings::{REVIEW_PARTS, Settings};
use crate::{daemon, facts, files, stop};

pub mod comparison;

/// How often the process that waits looks whether somebody has told it to end, and whether the goal is still at its gate
const LOOK: Duration = Duration::from_millis(250);
const LOOK_AT_QUEUE: Duration = Duration::from_secs(5);
/// How long a review has to end that somebody opens anew. The tool itself gets 5 seconds.
const TIME_TO_END: Duration = Duration::from_secs(10);
/// How long to wait for somebody else who opens a review of the same goal
const PATIENCE: Duration = Duration::from_secs(12);
/// How long the parts of a split may take. Somebody has just pressed a key.
pub const PARTS_LIMIT: Duration = Duration::from_secs(5);

// --- What there is to review --------------------------------------------------------

/// The review tool of the person
pub struct Tool {
    pub path: PathBuf,
    /// As a person calls it
    pub name: String,
    /// Does it need the terminal of the person?
    pub terminal: bool,
}

/// The name of the tool without the directory of the extension. Empty if the person has chosen none
pub fn tool_name(settings: &Settings) -> String {
    let name = settings.review_tool();
    name.rsplit('/').next().unwrap_or_default().into()
}

/// Fails if the person has chosen none, or one that cannot run.
pub fn tool(settings: &Settings) -> Result<Tool, String> {
    const NAME: &str = "PEFLEET_REVIEW_TOOL";
    let setting = settings.review_tool();
    if setting.is_empty() {
        return Err(format!(
            "no review tool is chosen. {NAME} names one, and docs/GATES.md says which there are"
        ));
    }
    let path = extension::named(settings, NAME, &setting).map_err(|why| {
        match daemon::running(&settings.home) {
            // Beside a daemon, every command uses the files that it has kept.
            Some(_) => format!("{why}. If the daemon is from before an update, restart it"),
            None => why,
        }
    })?;
    Ok(Tool {
        terminal: is_for_terminal(&path),
        name: tool_name(settings),
        path,
    })
}

fn is_for_terminal(tool: &Path) -> bool {
    let words = files::declared(tool, "review").unwrap_or_default();
    words.iter().any(|word| word.trim() == "terminal")
}

/// What one review shows: what is between two commits, or else some files
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Subject {
    /// The part of a split goal
    pub part: Option<String>,
    pub branch: String,
    pub from: String,
    /// Empty if it is about files
    pub to: String,
    pub paths: Vec<String>,
    /// The fingerprint of the files
    pub files: String,
}

impl Subject {
    pub fn is_change(&self) -> bool {
        !self.to.is_empty()
    }

    /// Do two reviews show the same thing, perhaps at different times?
    fn is_like(&self, other: &Subject) -> bool {
        (&self.part, self.is_change()) == (&other.part, other.is_change())
    }

    /// The commit as a person reads it
    pub fn short(&self) -> &str {
        self.to.get(..7).unwrap_or(&self.to)
    }

    /// For a person, after the words "the review of"
    pub fn in_words(&self) -> String {
        match &self.part {
            _ if !self.is_change() => "the files".into(),
            Some(part) => format!("{part} at {}", self.short()),
            None => self.short().into(),
        }
    }
}

/// What a review of the goal would show now. Without a change, for example because it is merged, the files, unless only the
/// commits count. `None` if there is nothing at all. With `base`, the change since the branch left that one. Fails if git
/// does not answer.
pub fn subject(
    settings: &Settings,
    goal: &Goal,
    look: Look,
    base: Option<&str>,
) -> Result<Option<Subject>, String> {
    if (look != Look::Files || base.is_some())
        && let Some(change) = change(settings, goal, base)?
    {
        return Ok(Some(change));
    }
    if base.is_some() {
        return Err("there is no change since then".into());
    }
    if look == Look::Commits {
        return Ok(None);
    }
    let paths = facts::artifact_files(settings, goal).into_iter();
    let paths = paths.map(|(_, path)| settings.cwd.join(path));
    let paths = paths.filter(|path| path.is_file());
    let paths: Vec<String> = paths
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    Ok((!paths.is_empty()).then(|| Subject {
        paths,
        files: facts::artifacts(settings, goal),
        ..Subject::default()
    }))
}

fn change(settings: &Settings, goal: &Goal, base: Option<&str>) -> Result<Option<Subject>, String> {
    match compared(settings, goal, base)? {
        Compared::Change(change) => Ok(Some(change)),
        Compared::NoBase { branch, .. } if let Some(base) = base => {
            Err(format!("{base} and {branch} have no commit in common"))
        }
        Compared::NoBase { .. } | Compared::Nothing => Ok(None),
    }
}

/// What the branch of a goal has that the one it goes to does not have
enum Compared {
    Nothing,
    Change(Subject),
    /// There is a branch, but nobody knows what to compare it with.
    NoBase {
        branch: String,
        to: String,
    },
}

/// Fails if git does not answer.
fn compared(settings: &Settings, goal: &Goal, base: Option<&str>) -> Result<Compared, String> {
    let (Some(branch), Some(worktree)) = (goal.text("branch"), goal.text("worktree")) else {
        return Ok(Compared::Nothing);
    };
    let own = goal
        .text("target")
        .map(|target| format!("refs/heads/{target}"));
    let since = base.map(String::from).or(own);
    if let Some(since) = since.as_ref().filter(|since| since.starts_with('-')) {
        return Err(format!("{since} is no branch"));
    }
    let to = facts::hear_branch_tip(settings, goal)?;
    if to.is_empty() {
        return Ok(Compared::Nothing);
    }
    let git = settings.git_for_questions();
    let dir = goal.text("repo").unwrap_or(worktree);
    let repo = Repo {
        git: &git,
        dir: Path::new(dir),
    };
    let from = since.and_then(|since| repo.merge_base(&since, &to));
    if git.was_silent() {
        return Err("git does not answer".into());
    }
    let branch = branch.into();
    Ok(match from {
        Some(from) if from == to => Compared::Nothing,
        Some(from) => Compared::Change(Subject {
            branch,
            from,
            to,
            ..Subject::default()
        }),
        None => Compared::NoBase { branch, to },
    })
}

pub fn observed_tip(settings: &Settings, review: &Review) -> Option<String> {
    let mut bounded = settings.clone();
    bounded.git_limit = bounded.git_limit.min(LOOK_AT_QUEUE);
    let queue = settings.store().read().ok()?;
    let at = review.record.at();
    let goal = queue.goal(at.goal).filter(|g| is_stopped_at(g, at))?;
    let dir = goal.text("repo").or(goal.text("worktree"))?;
    Repo {
        git: &bounded.git_for_questions(),
        dir: Path::new(dir),
    }
    .hear_branch_tip(&review.record.subject.branch)
    .ok()
    .flatten()
}

/// How the work is that reviews of a goal are about
#[derive(Default)]
pub struct Outlook {
    /// Does its gate need a look, and is there something to see?
    pub offers: bool,
    /// Where the branch of the goal is, and those of the parts that somebody has opened. Without those that nobody knows
    tips: BTreeMap<String, String>,
    /// The fingerprint of its files
    files: String,
    /// What the kernel has to know if the gate needs a finished review. Also without a review tool
    known: Option<Reviews>,
}

impl Outlook {
    /// This asks git. Without a review tool, only a gate that needs a review needs it.
    pub fn of(settings: &Settings, goal: &Goal) -> Outlook {
        let known = needed(settings, goal);
        if settings.review_tool().is_empty() {
            return Outlook {
                known,
                ..Outlook::default()
            };
        }
        let shown = goal
            .wants_look()
            .map(|look| subject(settings, goal, look, None));
        let mut outlook = Outlook {
            offers: matches!(shown, Some(Ok(Some(_)))),
            tips: BTreeMap::new(),
            files: facts::artifacts(settings, goal),
            known,
        };
        let Some(dir) = goal.text("repo").or(goal.text("worktree")) else {
            return outlook;
        };
        let repo = Repo {
            git: &settings.git_for_questions(),
            dir: Path::new(dir),
        };
        let reviews = of_goal(settings, goal.id()).into_iter();
        let reviews = reviews.map(|review| review.record.subject);
        for shown in reviews.filter(Subject::is_change) {
            if !outlook.tips.contains_key(&shown.branch)
                && let Ok(Some(tip)) = repo.hear_branch_tip(&shown.branch)
            {
                outlook.tips.insert(shown.branch, tip);
            }
        }
        outlook
    }

    /// Why a yes does not count yet, and whether the person can open what is missing in their review tool. `tip` is where the
    /// branch is.
    pub fn missing(&self, settings: &Settings, goal: &Goal, tip: &str) -> Option<(Missing, bool)> {
        let known = self.known.as_ref()?;
        let missing = goal.review_missing(&settings.kernel, known, tip)?;
        // Without a base, the tool could only show files, and that does not open the gate.
        let can_open = known.has_tool
            && known.change == Change::Some
            && matches!(missing.state, State::Open | State::Again);
        Some((missing, can_open))
    }

    /// Is the work another one by now than this review shows? `None` if nobody knows
    pub fn has_moved_since(&self, review: &Review) -> Option<bool> {
        let shown = &review.record.subject;
        match shown.is_change() {
            true => self.tips.get(&shown.branch).map(|tip| *tip != shown.to),
            false => Some(self.files != shown.files),
        }
    }
}

/// The parts of a goal that was split into several pull requests. Without a split there are none.
pub fn parts(settings: &Settings, goal: &Goal) -> Result<Vec<Subject>, String> {
    let Some(path) = files::find(settings, "extensions", REVIEW_PARTS) else {
        return Ok(Vec::new());
    };
    listed_parts(settings, goal, path)
}

fn listed_parts(settings: &Settings, goal: &Goal, path: PathBuf) -> Result<Vec<Subject>, String> {
    let scratch = Scratch::new("parts")?;
    let places = Places {
        state: files::goal_state_path(settings, goal.id())?,
        out: scratch.path().join("out"),
        err: scratch.path().join("err"),
    };
    let (out, err) = (places.out.clone(), places.err.clone());
    let job = extension::prepare_in(settings, goal, path, places).with(PARTS_LIMIT, Vec::new());
    let never = AtomicBool::new(false);
    let failed = |why: &str| format!("{REVIEW_PARTS} does not say which parts there are: {why}");
    match job.end(settings.stop.unwrap_or(&never))? {
        End::Exited(0) => {}
        End::TimedOut => return Err(failed("it takes too long")),
        _ => return Err(failed(&extension::last_words(&extension::read(&err)))),
    }
    let said = fs::read_to_string(&out).map_err(|e| failed(&e.to_string()))?;
    let all = Deserializer::from_str(&said).into_iter::<Value>();
    all.map(|part| {
        let part = part.map_err(|_| failed("it is no JSON"))?;
        let text = |key: &str| part[key].as_str().unwrap_or_default().to_string();
        let found = Subject {
            part: Some(text("name")),
            branch: text("branch"),
            from: text("from"),
            to: text("to"),
            ..Subject::default()
        };
        let is_whole = is_full(&found.from) && is_full(&found.to) && !text("name").is_empty();
        match is_whole && !text("name").contains(char::is_control) {
            true => Ok(found),
            false => Err(failed("a part is incomplete")),
        }
    })
    .collect()
}

// --- What is written down -----------------------------------------------------------

/// How a review has ended
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    Comments,
    /// The person has finished it and has no comments.
    Nothing,
    /// Nobody has finished it.
    Broken,
    /// Nobody needs it any more.
    Left,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Ended {
    pub at: Time,
    pub how: How,
    /// Why it was broken off, or why its comments were not sent at once
    #[serde(default)]
    pub why: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compared_with: Option<u64>,
    pub goal: String,
    pub gate: String,
    pub since: Time,
    /// As a person calls it
    pub tool: String,
    /// Is it in a terminal, so that it has no address?
    #[serde(default)]
    pub terminal: bool,
    #[serde(flatten)]
    pub subject: Subject,
    pub started_at: Time,
    #[serde(default)]
    pub ended: Option<Ended>,
}

impl Record {
    pub fn at(&self) -> At<'_> {
        At {
            goal: &self.goal,
            gate: &self.gate,
            since: self.since,
        }
    }

    /// A process that takes it for whole finds it so.
    fn write(&self, dir: &Path) -> Result<(), String> {
        let (new, file) = (
            dir.join(format!(".new.{}", process::id())),
            dir.join(RECORD),
        );
        let write = || {
            let mut options = OpenOptions::new();
            let options = options.create(true).write(true).truncate(true).mode(0o600);
            let text = serde_json::to_string(self)?;
            options.open(&new)?.write_all(text.as_bytes())?;
            fs::rename(&new, &file)
        };
        write().map_err(|error| format!("cannot write {}: {error}", file.display()))
    }
}

const RECORD: &str = "review.json";
/// The process that waits for the tool holds this.
const ALIVE: &str = "alive";
/// The tool writes its address here.
const ADDRESS: &str = "address";
/// Somebody tells the process that waits that nobody needs the review any more.
const END: &str = "end";
const OUT: &str = "out";
const ERR: &str = "err";
/// What the process that waits has to say itself
const LOG: &str = "log";

/// A review as it is written down
#[derive(Clone)]
pub struct Review {
    pub dir: PathBuf,
    pub record: Record,
    pub is_open: bool,
}

impl Review {
    fn read(dir: PathBuf) -> Option<Review> {
        let read =
            || -> Option<Record> { serde_json::from_slice(&fs::read(dir.join(RECORD)).ok()?).ok() };
        let mut record = read()?;
        let is_open = record.ended.is_none() && is_held(&dir.join(ALIVE));
        if record.ended.is_none() && !is_open {
            // It can have ended between the two looks.
            record = read()?;
            record.ended.get_or_insert(Ended {
                at: record.started_at,
                how: How::Broken,
                why: match extension::last_words(&extension::read(&dir.join(LOG))) {
                    none if none.is_empty() => "the process that waited for it is gone".into(),
                    words => format!("the process that waited for it is gone: {words}"),
                },
            });
        }
        Some(Review {
            dir,
            record,
            is_open,
        })
    }

    /// Where the person finds it. `None` if the tool has said nothing yet. Fails if that is no address.
    pub fn address(&self) -> Result<Option<String>, String> {
        let text = fs::read_to_string(self.dir.join(ADDRESS)).unwrap_or_default();
        let text = text.trim();
        let is_address = ["https://", "http://"].iter().any(|s| text.starts_with(s))
            && text.chars().all(|c| c.is_ascii_graphic());
        match text {
            "" => Ok(None),
            _ if is_address => Ok(Some(text.into())),
            _ => Err(format!("{} has given no address", self.record.tool)),
        }
    }

    pub fn errors(&self) -> PathBuf {
        self.dir.join(ERR)
    }

    /// All of them. Half a review is worse than a long one.
    pub fn comments(&self) -> String {
        extension::written(&self.said())
    }

    pub fn ended(&self, how: How) -> bool {
        self.record.ended.as_ref().is_some_and(|end| end.how == how)
    }

    /// Does it show something else than this, such as older work or the same compared with another commit?
    pub fn differs_from(&self, now: &Subject) -> bool {
        let shown = &self.record.subject;
        (&shown.from, &shown.to, &shown.files) != (&now.from, &now.to, &now.files)
    }

    /// The file with the comments
    pub fn said(&self) -> PathBuf {
        self.dir.join(OUT)
    }

    /// Tell the process that waits. It ends the tool.
    pub fn end(&self) -> Result<(), String> {
        if self.record.terminal {
            let tool = &self.record.tool;
            return Err(format!("{tool} is open in a terminal. End it there"));
        }
        let file = self.dir.join(END);
        let written = File::create(&file);
        written.map_err(|error| format!("cannot write {}: {error}", file.display()))?;
        let begun = Instant::now();
        while is_held(&self.dir.join(ALIVE)) {
            if begun.elapsed() > TIME_TO_END {
                return Err(format!("the review in {} does not end", self.record.tool));
            }
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }
}

/// All reviews of a goal, the oldest first
pub fn of_goal(settings: &Settings, id: &str) -> Vec<Review> {
    let Ok(dir) = files::reviews_path(settings, id) else {
        return Vec::new();
    };
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let reviews = entries.filter_map(|entry| {
        let number = number_of(&entry.file_name().to_string_lossy())?;
        Some((number, Review::read(entry.path())?))
    });
    let mut reviews: Vec<(u64, Review)> = reviews.collect();
    reviews.sort_by_key(|(number, _)| *number);
    reviews.into_iter().map(|(_, review)| review).collect()
}

/// An independent review at this park still needs attention.
pub(crate) fn park_review(settings: &Settings, goal: &Goal) -> bool {
    !settings.review_tool().is_empty()
        && of_goal(settings, goal.id()).iter().any(|r| {
            is_stopped_at(goal, r.record.at())
                && (r.is_open || r.ended(How::Comments) || r.ended(How::Nothing))
        })
}

/// Keep a recorded wait from hiding a separate review decision.
pub(crate) fn waits(
    settings: &Settings,
    queue: &pefleet_kernel::Queue,
    now: pefleet_kernel::Time,
) -> Vec<(
    pefleet_kernel::cards::Card,
    pefleet_kernel::cards::until::View,
)> {
    let mut waits = crate::facts::waits(settings, queue, now);
    waits.retain(|(card, _)| {
        card.park_report().is_none()
            || !card
                .goal
                .as_deref()
                .and_then(|id| queue.goal(id))
                .is_some_and(|goal| park_review(settings, goal))
    });
    waits
}

/// Those for this stop. Others say nothing about it.
pub fn of_stop(settings: &Settings, at: At) -> Vec<Review> {
    let mut reviews = of_goal(settings, at.goal);
    reviews.retain(|review| (&*review.record.gate, review.record.since) == (at.gate, at.since));
    reviews
}

/// The directories are called `<since>-<number>`, so that a person can tell them apart.
fn number_of(name: &str) -> Option<u64> {
    name.rsplit_once('-')?.1.parse().ok()
}

/// Of reviews for one stop, those whose comments go to the worker with the next no. A tool says all open comments
/// each time, so of several reviews of the same work, the last finished one counts.
pub fn with_comments(reviews: &[Review]) -> Vec<&Review> {
    let is_finished = |review: &&Review| review.ended(How::Comments) || review.ended(How::Nothing);
    let finished: Vec<&Review> = reviews.iter().filter(is_finished).collect();
    let is_last = |(at, review): &(usize, &&Review)| {
        let mut later = finished[at + 1..].iter();
        !later.any(|other| other.record.subject == review.record.subject)
    };
    let last = finished.iter().enumerate().filter(is_last);
    last.map(|(_, review)| *review)
        .filter(|review| review.ended(How::Comments))
        .collect()
}

/// Of reviews for one stop, those that the person has to know of: the latest of each thing, and whose comments still wait
pub fn to_show(reviews: &[Review]) -> Vec<&Review> {
    let wait: Vec<&Path> = with_comments(reviews).iter().map(|it| &*it.dir).collect();
    let shown = reviews.iter().enumerate().filter(|(at, review)| {
        let subject = &review.record.subject;
        let mut later = reviews[at + 1..].iter();
        let is_last = !later.any(|other| other.record.subject.is_like(subject));
        wait.contains(&&*review.dir) || is_last && !review.ended(How::Left)
    });
    shown.map(|(_, review)| review).collect()
}

/// The same as [`known`], if the goal is at a gate that needs a finished review. Nobody else has to wait for git.
pub fn needed(settings: &Settings, goal: &Goal) -> Option<Reviews> {
    let is_needed = goal.needs_review(&settings.kernel);
    is_needed.then(|| known(settings, goal))
}

/// Had the last finished review of this goal at its present stop no comments? Whether it was about the work as it is now
/// takes git, so nobody should decide anything with this.
pub fn has_finished(settings: &Settings, goal: &Goal) -> bool {
    let all = of_goal(settings, goal.id()).into_iter().rev();
    let mut finished = all.filter(|review| {
        let is_finished = review.ended(How::Comments) || review.ended(How::Nothing);
        is_finished && is_stopped_at(goal, review.record.at())
    });
    finished.next().is_some_and(|last| last.ended(How::Nothing))
}

/// What is known about the reviews at the present stop of a goal, for the kernel, which judges it
pub fn known(settings: &Settings, goal: &Goal) -> Reviews {
    for_revision(settings, goal, true)
}

/// A comparison is evidence for a decision about that revision only. A verdict
/// without a revision may have been written even before the merge.
pub fn for_revision(settings: &Settings, goal: &Goal, bound: bool) -> Reviews {
    let mut known = Reviews {
        change: Change::Some,
        has_tool: !settings.review_tool().is_empty(),
        whole: None,
        parts: Vec::new(),
        parts_show_all: false,
    };
    let (from, to) = match compared(settings, goal, None) {
        Ok(Compared::Change(change)) => (Some(change.from), change.to),
        Ok(Compared::NoBase { to, .. }) => (None, to),
        Ok(Compared::Nothing) => {
            known.change = Change::Nothing;
            return known;
        }
        Err(_) => {
            known.change = Change::Silent;
            return known;
        }
    };
    if from.is_none() {
        known.change = Change::NoBase;
    }
    let (gate, Some(since)) = (goal.step_name(), Stop::of(goal).and_then(|stop| stop.since)) else {
        return known;
    };
    let at = At {
        goal: goal.id(),
        gate: &gate,
        since,
    };
    let mut all = of_stop(settings, at);
    if !bound {
        all.retain(|review| review.record.compared_with.is_none());
    }
    let commented = with_comments(&all);
    let finished = |review: &Review| Finished {
        tool: review.record.tool.clone(),
        commit: review.record.subject.to.clone(),
        comments: commented.iter().any(|other| other.dir == review.dir),
        base: Some(review.record.subject.from.clone()).filter(|base| from.as_ref() != Some(base)),
    };
    let is_done = |review: &&Review| {
        let is_finished = review.ended(How::Comments) || review.ended(How::Nothing);
        is_finished && review.record.subject.is_change()
    };
    let done: Vec<&Review> = all.iter().filter(is_done).collect();
    let (parts, whole): (Vec<&Review>, Vec<&Review>) = done
        .iter()
        .partition(|review| review.record.subject.part.is_some());
    // With another base, it can have shown less. Its comments count all the same.
    let is_whole = |review: &&&Review| {
        let shown = &review.record.subject;
        shown.to != to || from.as_ref().is_none_or(|from| *from == shown.from)
    };
    let has_comments =
        |review: &&&Review| review.record.subject.to == to && finished(review).comments;
    let last = whole.iter().rev().find(has_comments);
    let last = last.or_else(|| whole.iter().rev().find(is_whole));
    known.whole = last.map(|review| finished(review));
    let is_enough = |it: &Finished| it.commit == to && !it.comments;
    known.parts = match known.whole.as_ref().is_some_and(is_enough) {
        _ if parts.is_empty() => Vec::new(),
        true => commented_parts(settings, goal, &parts, finished),
        // Without them, the whole can still be reviewed.
        false => self::parts(settings, goal)
            .unwrap_or_default()
            .into_iter()
            .map(|part| {
                let same = |review: &&&Review| {
                    let shown = &review.record.subject;
                    shown.part == part.part && (shown.to != part.to || shown.from == part.from)
                };
                Part {
                    review: parts.iter().rev().find(same).map(|review| finished(review)),
                    name: part.part.unwrap_or_default(),
                    commit: part.to,
                }
            })
            .collect(),
    };
    if !known.parts.is_empty() {
        known.parts_show_all =
            are_files_in_parts(settings, goal, from.as_deref(), &to, &known.parts);
    }
    known
}

/// Has one of the parts once had exactly the files of the goal, as `split/check` wants it of the last one? Fixes may have
/// come on top there. Only what came to the branch of the goal afterwards is in no part.
fn are_files_in_parts(
    settings: &Settings,
    goal: &Goal,
    from: Option<&str>,
    to: &str,
    parts: &[Part],
) -> bool {
    let git = settings.git_for_questions();
    let dir = goal.text("repo").or(goal.text("worktree"));
    let repo = Repo {
        git: &git,
        dir: Path::new(dir.unwrap_or_default()),
    };
    let mut parts = parts.iter().rev();
    parts.any(|part| repo.has_had_files_of(&part.commit, to, from))
}

/// The parts with comments, with the commit at which each is now. That needs only git.
fn commented_parts(
    settings: &Settings,
    goal: &Goal,
    parts: &[&Review],
    finished: impl Fn(&Review) -> Finished,
) -> Vec<Part> {
    let git = settings.git_for_questions();
    let dir = goal
        .text("repo")
        .or(goal.text("worktree"))
        .unwrap_or_default();
    let repo = Repo {
        git: &git,
        dir: Path::new(dir),
    };
    let commented = parts.iter().map(|review| (review, finished(review)));
    let commented = commented.filter(|(_, review)| review.comments);
    commented
        .filter_map(|(review, finished)| {
            let shown = &review.record.subject;
            let commit = match repo.hear_branch_tip(&shown.branch) {
                Ok(Some(tip)) => tip,
                // The part is gone, for example because it is merged. Nobody could open its review again.
                Ok(None) => return None,
                // Nobody knows where it is, so the comments count.
                Err(_) => shown.to.clone(),
            };
            Some(Part {
                name: shown.part.clone().unwrap_or_default(),
                commit,
                review: Some(finished),
            })
        })
        .collect()
}

/// What these reviews say, for the worker
pub fn feedback(reviews: &[&Review]) -> String {
    let each = reviews.iter().map(|review| {
        let shown = &review.record.subject;
        let what = match &shown.part {
            _ if !shown.is_change() => format!("of {}", shown.paths.join(", ")),
            Some(part) => format!(
                "of commit {} on the branch {} ({part})",
                shown.to, shown.branch
            ),
            None => format!("of commit {}", shown.to),
        };
        format!(
            "These are the comments of a review {what}, with the lines as they were there:\n{}",
            review.comments()
        )
    });
    each.collect::<Vec<_>>().join("\n\n")
}

/// For the person, such as "12 lines from your review in crit"
pub fn how_much(reviews: &[&Review]) -> String {
    let lines: usize = reviews.iter().map(|it| it.comments().lines().count()).sum();
    let lines = match lines {
        1 => "1 line".into(),
        many => format!("{many} lines"),
    };
    let tool = reviews.first().map_or("", |review| &review.record.tool);
    format!("{lines} from your review in {tool}")
}

// --- Opening one --------------------------------------------------------------------

pub enum Begun {
    /// It is open already, and shows the work as it is.
    Open(Review),
    /// It is open, and shows something else, mostly older work. Nothing was started.
    Older(Review),
    New(New),
}

/// A review that is written down, and whose tool has still to be started. It counts as open for as long as this exists.
pub struct New {
    pub review: Review,
    held: File,
}

/// Keep another process from opening a review while a person returns
/// a parked goal to its gate. Take this before the queue lock.
pub fn lock_reviews(settings: &Settings, id: &str) -> Result<File, String> {
    let dir = files::reviews_path(settings, id)?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|error| format!("cannot write into {}: {error}", dir.display()))?;
    lock(&dir.join("lock"))
}

/// Begin a review, if there is none of the same thing. With `again`, the one that is open ends first. Two that do this at the
/// same moment get one review.
pub fn begin(
    settings: &Settings,
    at: At,
    tool: &Tool,
    subject: &Subject,
    default_target: Option<String>,
    again: bool,
) -> Result<Begun, String> {
    let dir = files::reviews_path(settings, at.goal)?;
    let _locked = lock_reviews(settings, at.goal)?;
    // The goal may have gone back to review while we waited for the lock.
    if !settings
        .store()
        .read()?
        .goal(at.goal)
        .is_some_and(|goal| is_stopped_at(goal, at))
    {
        return Err("The goal has moved on. Open its current stop instead.".into());
    }
    if let Some(open) = open(settings, at, subject) {
        let is_older = open.differs_from(subject);
        match again {
            true => open.end()?,
            false if is_older => return Ok(Begun::Older(open)),
            false => return Ok(Begun::Open(open)),
        }
    }
    let own = next_directory(&dir, at.since)?;
    // Before the record, so that nobody takes it for one that was broken off
    let held = hold(&own.join(ALIVE))
        .map_err(|error| format!("cannot write into {}: {error}", own.display()))?;
    let record = Record {
        default_target,
        compared_with: None,
        goal: at.goal.into(),
        gate: at.gate.into(),
        since: at.since,
        tool: tool.name.clone(),
        terminal: tool.terminal,
        subject: subject.clone(),
        started_at: now(),
        ended: None,
    };
    record.write(&own)?;
    Ok(Begun::New(New {
        review: Review {
            dir: own,
            record,
            is_open: true,
        },
        held,
    }))
}

fn next_directory(dir: &Path, since: Time) -> Result<PathBuf, String> {
    let mut last = 0;
    let failed = |error| format!("cannot allocate a review in {}: {error}", dir.display());
    for entry in fs::read_dir(dir).map_err(failed)? {
        if let Some(n) = number_of(&entry.map_err(failed)?.file_name().to_string_lossy()) {
            last = last.max(n);
        }
    }
    let number = last.checked_add(1).ok_or("Too many reviews")?;
    let own = dir.join(format!("{since}-{number}"));
    DirBuilder::new().mode(0o700).create(&own).map_err(failed)?;
    Ok(own)
}

/// The review of the same thing that is open at this stop
pub fn open(settings: &Settings, at: At, subject: &Subject) -> Option<Review> {
    let mut reviews = of_stop(settings, at).into_iter();
    reviews.find(|review| review.is_open && review.record.subject.is_like(subject))
}

fn lock(path: &Path) -> Result<File, String> {
    let failed = |error| format!("cannot lock {}: {error}", path.display());
    let mut file = OpenOptions::new();
    let file = file.create(true).append(true).mode(0o600).open(path);
    let file = file.map_err(failed)?;
    let begun = Instant::now();
    loop {
        match flock(&file, libc::LOCK_EX | libc::LOCK_NB) {
            Ok(()) => return Ok(file),
            Err(error) if error.kind() != ErrorKind::WouldBlock => return Err(failed(error)),
            Err(_) if begun.elapsed() > PATIENCE => {
                return Err("somebody else is opening a review of this goal. Try again".into());
            }
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
}

impl New {
    /// Let a process of its own do the rest, which [`taken_over`] begins. It calls `pefleet` with these words.
    pub fn in_background(self, settings: &Settings, words: &[&str]) -> Result<Review, String> {
        let New { review, held } = self;
        let start = || {
            let given = settings.given.as_ref().ok_or(ErrorKind::NotFound)?;
            let mut log = OpenOptions::new();
            let log = log.create(true).append(true).mode(0o600);
            let log = log.open(review.dir.join(LOG))?;
            let mut command = daemon::in_background(given);
            // The standard input is what it holds the review with. So there is no moment at which nobody does, and no
            // program that it starts gets the file.
            let command = command.args(words).stdin(Stdio::from(held));
            command.stdout(log.try_clone()?).stderr(log).spawn()
        };
        match start() {
            Ok(_) => Ok(review),
            Err(error) => {
                let error: std::io::Error = error;
                let why = format!("cannot start pefleet for it: {error}");
                finish(&review, How::Broken, &why);
                Err(why)
            }
        }
    }

    /// Start the tool here, and wait until the review is over. A tool for the terminal gets the one of this process.
    pub fn run(self, settings: &Settings, goal: &Goal, tool: &Tool) -> Review {
        let (how, why) = wait_for_tool(&self.review, settings, goal, tool);
        finish(&self.review, how, &why)
    }
}

/// The review in this directory, for the process that was started for it
pub fn taken_over(settings: &Settings, id: &str, name: &str) -> Result<New, String> {
    let dir = files::reviews_path(settings, id)?.join(name);
    let failed = || format!("there is no review {name} of {id}");
    number_of(name)
        .filter(|_| !name.contains('/'))
        .ok_or_else(failed)?;
    let held = hold(&dir.join(ALIVE)).map_err(|_| failed())?;
    let review = Review::read(dir).filter(|review| review.is_open);
    let review = review.ok_or_else(failed)?;
    Ok(New { review, held })
}

/// Write down how a review has ended. If somebody has removed its goal, there is no place for that, and nobody asks.
pub fn finish(review: &Review, how: How, why: &str) -> Review {
    let mut review = review.clone();
    review.is_open = false;
    let why = why.into();
    review.record.ended = Some(Ended {
        at: now(),
        how,
        why,
    });
    let _ = review.record.write(&review.dir);
    review
}

fn wait_for_tool(review: &Review, settings: &Settings, goal: &Goal, tool: &Tool) -> (How, String) {
    let shown = &review.record.subject;
    let file = |name: &str| review.dir.join(name);
    let places = match files::goal_state_path(settings, goal.id()) {
        Ok(state) => Places {
            state,
            out: file(OUT),
            err: file(ERR),
        },
        Err(why) => return (How::Broken, why),
    };
    let more = [
        ("PEFLEET_SHOW_FROM", shown.from.clone().into()),
        ("PEFLEET_SHOW_TO", shown.to.clone().into()),
        ("PEFLEET_SHOW_FILES", shown.paths.join("\n").into()),
        ("PEFLEET_SHOW_ADDRESS", file(ADDRESS).into_os_string()),
    ];
    let more = more.map(|(name, value)| (OsString::from(name), value));
    let job = extension::prepare_in(settings, goal, tool.path.clone(), places);
    let job = job.with(Duration::ZERO, more.into());
    let (end, reason) = match tool.terminal {
        // The person is there, and ends it themselves.
        true => (job.end_on_terminal(), None),
        false => {
            let over = AtomicBool::new(false);
            let (done, is_done) = mpsc::channel::<()>();
            thread::scope(|scope| {
                let over = &over;
                let watch = move || watch(review, settings, over, &is_done);
                let watcher = stop::without_signals(|| scope.spawn(watch));
                let end = job.end(over);
                drop(done);
                (end, watcher.join().unwrap_or_default())
            })
        }
    };
    let broken = |why: String| (How::Broken, why);
    match end {
        Err(why) => broken(why),
        Ok(End::Exited(0)) => (How::Nothing, String::new()),
        Ok(End::Exited(10)) if !review.comments().trim().is_empty() => {
            (How::Comments, String::new())
        }
        Ok(End::Exited(10)) => broken("it has comments and does not say which".into()),
        // Also if it ended by itself at that moment
        Ok(_) if reason.is_some() => reason.unwrap_or((How::Left, String::new())),
        Ok(End::NoDirectory) => broken("its worktree is gone".into()),
        Ok(end) => broken(match extension::last_words(&extension::read(&file(ERR))) {
            none if none.is_empty() => format!("it has ended with {} and no word", end.code()),
            words => words,
        }),
    }
}

/// Set `over` as soon as nobody needs the review any more, and say why. `is_done` ends this.
fn watch(
    review: &Review,
    settings: &Settings,
    over: &AtomicBool,
    is_done: &mpsc::Receiver<()>,
) -> Option<(How, String)> {
    let at = review.record.at();
    let mut looked = Instant::now();
    let reason = loop {
        if is_done.recv_timeout(LOOK) != Err(RecvTimeoutError::Timeout) {
            return None;
        }
        if settings.stopped() {
            break (How::Broken, "pefleet was told to end".into());
        }
        if !review.dir.exists() {
            break (How::Left, "its goal was removed".into());
        }
        if review.dir.join(END).exists() {
            break (How::Left, "somebody has ended it".into());
        }
        if looked.elapsed() < LOOK_AT_QUEUE {
            continue;
        }
        looked = Instant::now();
        // If nobody can read the queue at the moment, the goal may well be there.
        let queue = settings.store().read();
        if queue.is_ok_and(|queue| {
            !queue
                .goal(at.goal)
                .is_some_and(|goal| is_stopped_at(goal, at))
        }) {
            break (How::Left, "the goal has moved on".into());
        }
    };
    over.store(true, Ordering::Relaxed);
    Some(reason)
}
