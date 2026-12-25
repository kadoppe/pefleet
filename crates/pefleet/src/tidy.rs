//! Cleaning up after goals that are over: first the worktree and the place of the worker, then the branch and the
//! entry in the queue. Each pass looks at everything anew, so it also goes on with what another one has left half done.
//!
//! What cannot be proved to be merged stays. Without a person, a goal is over only if it is done and the workspace
//! proves that its work has landed, or a follower has found its commit to be merged. The second is no proof for
//! deleting the branch. `clean` is the word of a person, so after that the entry goes in any case, but the
//! branch still needs the proof.
//!
//! [`Engine::leave`] is for a goal that a person has taken out of the queue, whatever became of its work.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use pefleet_kernel::json::get;
use pefleet_kernel::text::agent_name;
use pefleet_kernel::tidying::{self, BranchUse, Next};
use pefleet_kernel::{Event, Goal, Queue, Stamp, Status, Time};

use crate::chain::{Chain, Halt, contain};
use crate::checks::Held;
use crate::drivers::program::quoted;
use crate::drivers::{self, Landed, NoAnswer, Presence, Proof, Work, Workspace};
use crate::engine::{Engine, Failure, Fault, Refused, local_time, now, say};
use crate::facts;
use crate::files;
use crate::settings::Settings;
use crate::setup;

/// What cleaning up can do for a goal now
pub enum Verdict {
    /// Remove its worktree. `merged` says where the work is, as in `in main`.
    Worktree { seen: Stamp, merged: String },
    /// Take it out of the queue.
    Entry { seen: Stamp, branch: Branch },
    /// It stays for now.
    Stays { why: String, wait: Wait },
}

/// What becomes of the branch when the entry goes
pub enum Branch {
    Delete(Proof),
    /// It stays, for this reason.
    Keep(String),
    Gone,
}

/// What a goal that stays waits for
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// A merge that pefleet will notice. `pushed` goals may be merged elsewhere, in a way that the repository does
    /// not show.
    Merge { pushed: bool },
    /// Something that comes to an end by itself
    Moment,
    /// It is over, but cannot be cleaned up.
    Kept,
    /// The worker is not free, and that may last until a person has a look.
    Look,
    /// Nobody can tell now, because the repository, the terminal or the queue does not answer.
    NoAnswer,
    /// Nothing that pefleet can wait for. A person or another goal decides.
    Person,
}

/// Goals that stay, by what the daemon has to know about them
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Staying {
    /// They wait for a merge that will be noticed.
    pub unmerged: Vec<String>,
    /// They may be merged already, but nobody can tell here.
    pub pushed: Vec<String>,
    /// They cannot be cleaned up, and perhaps never. With the reason.
    pub stuck: Vec<(String, String)>,
    /// How many wait for something that comes to an end by itself
    pub others: usize,
}

fn stays(why: impl Into<String>, wait: Wait) -> Verdict {
    let why = why.into();
    Verdict::Stays { why, wait }
}

fn by_hand(why: &str) -> Verdict {
    stays(format!("{why}: clean it yourself"), Wait::Person)
}

/// That the work of a goal was taken over, when, and with which agent. Only `adopt` does that, whoever calls it.
pub fn taken_over(goal: &Goal) -> String {
    let adopted = goal.get("adopted");
    let mut how = String::from("adopt");
    if let Some(at) = get(adopted, "at").as_i64() {
        how += &format!(" at {}", local_time(at));
    }
    // With a workspace, pefleet has started another worker since. An older version has left the agent there all the same.
    let agent = match goal.text("workspace") {
        Some(_) => &serde_json::Value::Null,
        None => get(adopted, "agent"),
    };
    let known = |key| get(agent, key).as_str().filter(|text| !text.is_empty());
    match (known("name"), known("pane")) {
        (Some(name), _) => how += &format!(", with the agent {name}"),
        (None, Some(pane)) => how += &format!(", with the agent in the pane {pane}"),
        (None, None) => {}
    }
    format!("taken over ({how})")
}

/// Why pefleet leaves such a goal alone, and what a person does once nobody needs it
fn left_to_a_person(settings: &Settings, goal: &Goal) -> Verdict {
    let clean = settings.command(&format!("clean {}", goal.id()));
    let placed = goal.text("workspace").is_some();
    let worker = match get(goal.get("adopted"), "agent").is_null() {
        _ if placed => " (this also closes its worker)".into(),
        true => String::new(),
        false => {
            let name = agent_name(goal.id());
            format!(" (if the agent {name} still runs, this does not end it, but says how to)")
        }
    };
    let how = taken_over(goal);
    let why = format!("{how}: clean it yourself: {clean}{worker}");
    stays(why, Wait::Person)
}

/// Asks about workers for one look at all goals.
struct Asking<'a> {
    settings: &'a Settings,
    queue: &'a Queue,
    /// The terminals that did not answer. They are not asked again: each question could take as long as the first one,
    /// and the next look comes soon.
    silent: RefCell<BTreeSet<String>>,
}

impl<'a> Asking<'a> {
    fn new(settings: &'a Settings, queue: &'a Queue) -> Self {
        Asking {
            settings,
            queue,
            silent: RefCell::default(),
        }
    }

    fn presence(&self, goal: &Goal) -> Presence {
        let terminal = facts::backend(self.settings, goal);
        if self.silent.borrow().contains(terminal) {
            return Presence::NoAnswer;
        }
        let presence = facts::presence(self.settings, goal);
        if presence == Presence::NoAnswer {
            self.silent.borrow_mut().insert(terminal.into());
        }
        presence
    }
}

/// Is the worker in the middle of something, or does it ask something? One that is gone is not. But without an answer
/// nobody knows that, so then it counts as busy.
fn busy(asking: &Asking, goal: &Goal) -> Option<(String, Wait)> {
    use drivers::Status::{Blocked, Done, Idle, Other, Working};
    let status = match asking.presence(goal) {
        Presence::Gone => return None,
        Presence::NoAnswer => {
            return Some((facts::why_silent(asking.settings, goal), Wait::NoAnswer));
        }
        Presence::Alive { status, .. } => status,
    };
    let person = |why: String| Some((why, Wait::Look));
    match status {
        Idle | Done => None,
        Working => Some(("its worker is working".into(), Wait::Moment)),
        Blocked => person("its worker is at a dialog".into()),
        Other(word) => person(format!("its worker is in an unknown state ({word})")),
    }
}

/// Is the place of a goal of use to somebody, although its worker is free? This is for a goal whose place is about to be
/// closed.
fn used(asking: &Asking, goal: &Goal) -> Option<(String, Wait)> {
    // Without one, nothing is closed.
    goal.text("workspace")?;
    match facts::stranger(asking.settings, goal) {
        Ok(why) => Some((why?, Wait::Look)),
        Err(NoAnswer) => {
            let why = facts::why_silent(asking.settings, goal);
            Some((why, Wait::NoAnswer))
        }
    }
}

/// Ask about the work of all these goals, once for each repository.
fn ask<'a>(settings: &Settings, goals: &[&'a Goal]) -> BTreeMap<&'a str, Result<Landed, String>> {
    let mut by_repo: BTreeMap<&str, Vec<&Goal>> = BTreeMap::new();
    let mut answers = BTreeMap::new();
    for goal in goals {
        match goal.text("repo") {
            Some(repo) => by_repo.entry(repo).or_default().push(goal),
            None => {
                // Nothing changes that, so nobody waits for another answer.
                let why = "the queue does not name its repository".into();
                answers.insert(goal.id(), Ok(Landed::Unknown(why)));
            }
        }
    }
    for (repo, goals) in by_repo {
        let text = |goal: &Goal, key| goal.text(key).map(String::from);
        let works: Vec<Work> = goals
            .iter()
            .map(|goal| Work {
                branch: text(goal, "branch").unwrap_or_default(),
                target: text(goal, "target"),
                base: text(goal, "base_ref"),
                started: text(goal, "base_commit"),
                since: goal.begun_at(),
                worktree: goal.text("worktree").map(Into::into),
                merged: goal.merged_commit().map(String::from),
            })
            .collect();
        match settings.worktrees().landed(Path::new(repo), &works) {
            Ok(found) => {
                answers.extend(goals.iter().map(|goal| goal.id()).zip(found));
            }
            Err(why) => {
                answers.extend(goals.iter().map(|goal| (goal.id(), Err(why.clone()))));
            }
        }
    }
    answers
}

/// The same as [`judge`], for whoever tells somebody about it or decides by it without another look. git and the
/// terminals are asked after the queue was read, and meanwhile another pefleet can have cleaned up. Then their answers
/// do not fit the queue, and a branch that was deleted as it should be looks as if it was lost. So all that is said about
/// a goal that has changed since or has left the queue is just that. It is not left out, because the daemon ends if
/// nothing is left in the queue that it has read, and there may be new goals by now.
fn judge_if_unchanged(
    settings: &Settings,
    queue: &Queue,
    now: Time,
    entries_only: bool,
) -> Vec<(String, Verdict)> {
    let goals = queue
        .goals()
        .iter()
        .filter(|g| !entries_only || g.text("worktree").is_none());
    let mut verdicts = judge(settings, queue, now, false, goals);
    if verdicts.is_empty() {
        return verdicts;
    }
    match settings.store().read() {
        Ok(later) => {
            for (id, verdict) in &mut verdicts {
                let why = match later.goal(id) {
                    None => "has left the queue meanwhile",
                    goal if goal != queue.goal(id) => "has changed meanwhile",
                    Some(_) => continue,
                };
                *verdict = stays(why, Wait::Moment);
            }
        }
        Err(why) => {
            for (_, verdict) in &mut verdicts {
                *verdict = stays(why.clone(), Wait::NoAnswer);
            }
        }
    }
    verdicts
}

/// Look at all done goals that cleaning up is for, in the order of the queue. This changes nothing. `at_once` does not
/// wait before it tries again what did not work.
fn judge<'a>(
    settings: &Settings,
    queue: &Queue,
    now: Time,
    at_once: bool,
    goals: impl Iterator<Item = &'a Goal>,
) -> Vec<(String, Verdict)> {
    let goals = goals.map(|goal| (goal, queue.tidy_next(goal)));
    let goals: Vec<(&Goal, Next)> = goals.filter(|(_, next)| *next != Next::Nothing).collect();
    let open = |next: &Next| matches!(next, Next::Worktree | Next::Entry | Next::Needed(_));
    let asked = goals.iter().filter(|(_, next)| open(next));
    let asked: Vec<&Goal> = asked.map(|(goal, _)| *goal).collect();
    let mut landed = ask(settings, &asked);
    let asking = Asking::new(settings, queue);
    let verdict = |(goal, next): (&Goal, Next)| {
        let found = landed.remove(goal.id());
        let found = found.unwrap_or_else(|| Err("the queue has its ID twice".into()));
        let too_early = !at_once && goal.kept_for_now(&settings.kernel, now);
        let verdict = match next {
            Next::Nothing => return None,
            Next::Later(why) => stays(why, Wait::Moment),
            Next::Adopted => left_to_a_person(settings, goal),
            Next::Needed(by) => {
                let by = format!("needed by {}", by.join(", "));
                let why = match found {
                    Ok(Landed::In(proof)) => format!("in {}, {by}", proof.into),
                    Ok(Landed::Said { into }) => format!("merged into {into}, {by}"),
                    _ => by,
                };
                stays(why, Wait::Person)
            }
            Next::Worktree => with_worktree(&asking, goal, found, too_early),
            Next::Entry => without_worktree(settings, queue, goal, found, too_early),
        };
        Some((goal.id().to_string(), verdict))
    };
    goals.into_iter().filter_map(verdict).collect()
}

fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.into())
}

/// Why another goal still needs the worktree of this one: it is not over, or its worker may be busy there. The kernel
/// compares names, but a directory can have several.
fn needed_inside(asking: &Asking, goal: &Goal) -> Option<(String, Wait)> {
    let worktree = real(Path::new(goal.text("worktree")?));
    let others = asking.queue.goals().iter();
    let others = others.filter(|other| other.id() != goal.id());
    let mut inside = others.filter(|other| {
        let mut places = other.places();
        places.any(|place| real(Path::new(place)).starts_with(&worktree))
    });
    inside.find_map(|other| {
        let over = matches!(other.status(), Status::Done { .. }) && !other.has_errand();
        let wait = match over {
            true => busy(asking, other)?.1,
            false => Wait::Moment,
        };
        let id = other.id();
        let why = match wait {
            Wait::NoAnswer => format!(
                "{id} has its worktree too, and {}",
                facts::why_silent(asking.settings, other)
            ),
            _ => format!("{id} works in its worktree"),
        };
        Some((why, wait))
    })
}

fn with_worktree(
    asking: &Asking,
    goal: &Goal,
    landed: Result<Landed, String>,
    too_early: bool,
) -> Verdict {
    let merged = match landed {
        // An empty branch is in every target. The result may be only on the screen, so a person must have seen it.
        Ok(Landed::In(proof)) if !proof.has_commits && !goal.approved_at_the_end() => {
            return by_hand("it has no commits");
        }
        Ok(Landed::In(proof)) => format!("in {}", proof.into),
        Ok(Landed::Said { into }) => format!("merged into {into}"),
        Ok(Landed::NotYet { into }) => {
            let pushed = goal.may_have_pushed();
            return stays(format!("not in {into} yet"), Wait::Merge { pushed });
        }
        Ok(Landed::NoBranch) => return by_hand("its branch is gone"),
        Ok(Landed::Unknown(why)) => return by_hand(&why),
        Err(why) => return stays(why, Wait::NoAnswer),
    };
    if let Some(why) = goal.kept().filter(|_| too_early) {
        return stays(format!("kept: {why}"), Wait::Kept);
    }
    let inside = || needed_inside(asking, goal);
    let used = busy(asking, goal).or_else(|| used(asking, goal));
    match used.or_else(inside) {
        Some((why, wait)) => stays(format!("{merged}, {why}"), wait),
        None => {
            let seen = goal.stamp();
            Verdict::Worktree { seen, merged }
        }
    }
}

fn without_worktree(
    settings: &Settings,
    queue: &Queue,
    goal: &Goal,
    landed: Result<Landed, String>,
    too_early: bool,
) -> Verdict {
    if let Some(why) = goal.kept().filter(|_| too_early) {
        return stays(format!("kept: {why}"), Wait::Kept);
    }
    // It was merged when its worktree went. If that cannot be shown any more, no person has said that it is over: there
    // is a new commit, or the target was moved back or deleted.
    if goal.tidied() {
        match &landed {
            Ok(Landed::NotYet { into }) => {
                let pushed = goal.may_have_pushed();
                return stays(format!("not in {into} any more"), Wait::Merge { pushed });
            }
            Ok(Landed::Unknown(why)) => return by_hand(why),
            Ok(Landed::In(_) | Landed::Said { .. } | Landed::NoBranch) | Err(_) => {}
        }
    }
    let branch = match landed {
        // Only what pefleet has made is for pefleet to delete.
        Ok(Landed::NoBranch) => Branch::Gone,
        _ if !goal.get("adopted").is_null() || goal.text("base_ref").is_none() => {
            Branch::Keep("pefleet did not create it".into())
        }
        Ok(Landed::In(proof)) => match queue.branch_use(goal, &settings.kernel) {
            BranchUse::Unfinished(other) => {
                return stays(format!("its branch is used by {other}"), Wait::Person);
            }
            BranchUse::Done(other) => Branch::Keep(format!("{other} uses it too")),
            BranchUse::Free if is_base(settings, &proof.branch) => {
                Branch::Keep("other goals start from it (PEFLEET_BASE)".into())
            }
            BranchUse::Free => match &proof.in_use {
                Some(why) => {
                    return stays(format!("its branch stays, because {why}"), Wait::Person);
                }
                None => Branch::Delete(proof),
            },
        },
        Ok(Landed::NotYet { into }) => {
            let branch = goal.text("branch").unwrap_or_default();
            Branch::Keep(format!(
                "it is not in {into}. To delete it: git branch -D {branch}"
            ))
        }
        Ok(Landed::Said { into }) => {
            let branch = goal.text("branch").unwrap_or_default();
            Branch::Keep(format!(
                "it was merged into {into}, but git cannot prove that. To delete it: git branch -D {branch}"
            ))
        }
        Ok(Landed::Unknown(why)) => Branch::Keep(why),
        Err(why) => return stays(why, Wait::NoAnswer),
    };
    let seen = goal.stamp();
    Verdict::Entry { seen, branch }
}

fn is_base(settings: &Settings, branch: &str) -> bool {
    tidying::names(&settings.base, branch)
}

/// Why each of the goals stays that cleaning up is for, and whether something has gone wrong. This is right after a
/// pass, so what could go on now did not work.
pub fn left(settings: &Settings, queue: &Queue, now: Time) -> Vec<(String, String, bool)> {
    let verdicts = judge_if_unchanged(settings, queue, now, false).into_iter();
    let why = |(id, verdict): (String, Verdict)| {
        let kept = queue.goal(&id).and_then(Goal::kept);
        let (text, failed) = match verdict {
            Verdict::Stays { why, wait } => (why, wait == Wait::Kept),
            Verdict::Worktree { .. } | Verdict::Entry { .. } => match kept {
                Some(why) => (format!("kept: {why}"), true),
                None => ("has changed meanwhile. Try again".into(), true),
            },
        };
        (id, text, failed)
    };
    verdicts.map(why).collect()
}

/// What `list` says about the goals that cleaning up is for
pub fn notes(settings: &Settings, queue: &Queue, now: Time) -> BTreeMap<String, String> {
    let verdicts = judge_if_unchanged(settings, queue, now, queue.shortage().is_some()).into_iter();
    let note = |(id, verdict): (String, Verdict)| {
        let next = "cleaned up in the next round";
        let kept = queue.goal(&id).and_then(Goal::kept);
        let text = match (verdict, kept) {
            (Verdict::Stays { why, .. }, _) => why,
            (_, Some(why)) => format!("kept: {why}"),
            (Verdict::Worktree { merged, .. }, None) => format!("{merged}, {next}"),
            (Verdict::Entry { .. }, None) => next.into(),
        };
        (id, text)
    };
    verdicts.map(note).collect()
}

/// A person may want to remove an empty branch's worktree. Unlike automatic
/// tidying, keep checking the worker and files even in that case.
fn review_tree(asking: &Asking, goal: &Goal, proof: &Proof) -> Result<(), String> {
    let settings = asking.settings;
    let repo = goal.text("repo").ok_or("unknown repository")?;
    let dir = goal.text("worktree").ok_or("unknown worktree")?;
    if !goal.get("cleaning").is_null() {
        return Err("cleanup already in progress".into());
    }
    if goal.text("base_ref").is_none_or(str::is_empty) || goal.text("pull_request").is_some() {
        return Err("pefleet did not create the branch".into());
    }
    if let Some((why, _)) = busy(asking, goal)
        .or_else(|| used(asking, goal))
        .or_else(|| needed_inside(asking, goal))
    {
        return Err(why);
    }
    if goal.text("workspace").is_none() && !matches!(asking.presence(goal), Presence::Gone) {
        return Err("cannot rule out a worker with no recorded place".into());
    }
    settings.worktrees().review_cleanup(
        Path::new(repo),
        Path::new(dir),
        &setup::left_behind(goal),
        proof,
    )
}

/// A suggestion for human review never becomes a verdict that a round can act on.
fn advice(asking: &Asking, goal: &Goal, found: Result<Landed, String>) -> Result<String, String> {
    let proof = match found {
        Ok(Landed::In(proof)) => proof,
        Ok(Landed::NotYet { into }) => {
            return Err(format!("not in {into}, work may be unpublished"));
        }
        Ok(Landed::Said { into }) => {
            return Err(format!(
                "reported merged into {into}, but git cannot confirm it"
            ));
        }
        Ok(Landed::NoBranch) => return Err("its branch is gone".into()),
        Ok(Landed::Unknown(why)) => return Err(why),
        Err(_) => return Err("cannot verify the branch and target".into()),
    };
    let start = goal
        .text("base_commit")
        .filter(|s| !s.is_empty())
        .ok_or("unknown starting commit")?;
    let evidence = if start == proof.commit {
        "at its starting commit".to_string()
    } else if proof.has_commits {
        format!("in {}", proof.into)
    } else {
        return Err("cannot confirm its commit history".into());
    };
    review_tree(asking, goal, &proof).map_err(|why| format!("{evidence}, {why}"))?;
    let clean = asking.settings.command(&format!(
        "clean {}",
        pefleet_kernel::text::quoted(goal.id())
    ));
    Ok(format!(
        "candidate for review ({evidence}, clean worktree). Check open PRs and screen results before {clean} (closes the worker)"
    ))
}

/// Only for a disk warning. The queue may change while git or the terminal answers.
pub fn disk_notes(settings: &Settings, queue: &Queue) -> Vec<(String, String)> {
    let goals: Vec<_> = queue
        .done_worktrees()
        .map(|goal| (goal, queue.tidy_next(goal)))
        .collect();
    if goals.is_empty() {
        return Vec::new();
    }
    if queue.check_usable().is_err()
        || !matches!(pefleet_kernel::problems::problems(&queue.to_json()), Ok(problems) if problems.is_empty())
    {
        return goals
            .into_iter()
            .map(|(goal, _)| (goal.id().to_string(), "keep: invalid queue".into()))
            .collect();
    }
    let open: Vec<_> = goals
        .iter()
        .filter(|(_, next)| *next == Next::Worktree)
        .map(|(goal, _)| *goal)
        .collect();
    let mut answers = ask(settings, &open);
    let asking = Asking::new(settings, queue);
    let mut notes = Vec::new();
    for (goal, next) in goals {
        let assessment = match next {
            Next::Worktree => advice(
                &asking,
                goal,
                answers
                    .remove(goal.id())
                    .unwrap_or_else(|| Err("no answer".into())),
            ),
            Next::Later(why) => Err(why),
            Next::Adopted => Err("work taken over from a person".into()),
            _ => Err("cannot verify the worktree".into()),
        };
        notes.push((goal.id().to_string(), assessment));
    }
    let changed = match settings.store().read() {
        Ok(later) if later.goals() == queue.goals() => None,
        Ok(_) => Some("queue changed during inspection"),
        Err(_) => Some("cannot reread the queue"),
    };
    notes
        .into_iter()
        .map(|(id, assessment)| {
            let note = match (changed, assessment) {
                (Some(why), _) => format!("keep: {why}"),
                (None, Err(why)) => format!("keep: {why}"),
                (None, Ok(text)) => text,
            };
            (id, pefleet_kernel::text::visible(&note))
        })
        .collect()
}

/// What the daemon has to know at the end of a round
pub fn staying(settings: &Settings, queue: &Queue) -> Staying {
    let mut staying = Staying::default();
    for (id, verdict) in judge_if_unchanged(settings, queue, now(), false) {
        let (why, wait) = match verdict {
            Verdict::Stays { why, wait } => (why, wait),
            // Merged since the pass, for example. The next round does it.
            Verdict::Worktree { .. } | Verdict::Entry { .. } => (String::new(), Wait::Moment),
        };
        match wait {
            Wait::Merge { pushed: false } => staying.unmerged.push(id),
            Wait::Merge { pushed: true } => staying.pushed.push(id),
            Wait::Kept | Wait::NoAnswer | Wait::Look => staying.stuck.push((id, why)),
            Wait::Moment => staying.others += 1,
            Wait::Person => {}
        }
    }
    staying
}

/// Does the worktree of a goal belong to whoever began the work: was it there before pefleet, or does an agent that was
/// taken over go on in it?
fn is_of_a_person(goal: &Goal) -> bool {
    let adopted = |key| get(goal.get("adopted"), key);
    let was_there = !adopted("worktree").is_null() && adopted("worktree") == goal.get("worktree");
    was_there || !adopted("agent").is_null() && goal.text("workspace").is_none()
}

/// Can there be a worker or a worktree that pefleet has made for this goal? One that never started has neither.
pub fn leaves_something(goal: &Goal) -> bool {
    ["workspace", "worktree", "workdir"]
        .iter()
        .any(|key| goal.text(key).is_some())
}

/// What `rm --keep` says about what it leaves behind. Asks nobody.
pub fn left_alone(goal: &Goal) -> Vec<String> {
    let place = goal.text("workspace").map(|place| {
        format!(
            "Its place {place} stays open, and a worker that runs there goes on. pefleet does not close it any more"
        )
    });
    let worktree = goal
        .text("worktree")
        .map(|worktree| format!("The worktree and its branch are kept: {worktree}"));
    place.into_iter().chain(worktree).collect()
}

/// Why a worktree stayed when its goal was removed
enum Kept {
    /// The goal with this ID uses it, so nobody is told to remove it.
    For(String),
    Because(String),
}

impl From<String> for Kept {
    fn from(why: String) -> Self {
        Kept::Because(why)
    }
}

/// What a person hears about such a worktree. git itself refuses only for some of the reasons, and then `--force` helps,
/// so this has to say what is lost.
fn stayed(goal: &Goal, worktree: &str, kept: Kept) -> String {
    let start = format!("The worktree and its branch are kept: {worktree}\n  Why: ");
    let why = match kept {
        Kept::For(other) => return format!("{start}the goal {other} uses it"),
        Kept::Because(why) => why,
    };
    let repo = goal.text("repo").unwrap_or(worktree);
    let (repo, place) = (quoted(Path::new(repo)), quoted(Path::new(worktree)));
    format!(
        "{start}{why}\n  If nobody needs it: first commit on a branch what you want to keep, because the rest is lost. Then: git -C {repo} worktree remove {place}\n  For files that are not committed, and for submodules, git wants --force"
    )
}

/// How a pass ended
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    Complete,
    /// The time was over. There may be more to do.
    Cut,
}

impl Engine {
    /// Clean up after every goal that is over, until nothing changes any more: when one goal leaves the queue, another
    /// that it was built on can follow.
    pub fn tidy(&self, at_once: bool, limit: Option<Duration>) -> Pass {
        let start = Instant::now();
        // What did not work is not tried twice in a pass.
        let mut tried = BTreeSet::new();
        let mut acted = false;
        loop {
            let Some(queue) = self.look() else {
                return Pass::Complete;
            };
            let mut moved = false;
            for (id, verdict) in judge(&self.settings, &queue, now(), at_once, queue.goals().iter())
            {
                if tried.contains(&id) || matches!(verdict, Verdict::Stays { .. }) {
                    continue;
                }
                if self.is_over() {
                    return Pass::Complete;
                }
                // Each pass does something, however short the limit is.
                if acted && limit.is_some_and(|limit| start.elapsed() > limit) {
                    return Pass::Cut;
                }
                acted = true;
                let done = contain(|| match verdict {
                    Verdict::Worktree { seen, .. } => self.tidy_worktree(&queue, &id, seen),
                    // Removing the worktrees of other goals may have taken long, and the branch can be merged by now.
                    // Nobody would look at it again. That it can go is checked when it goes.
                    Verdict::Entry {
                        branch: Branch::Keep(_),
                        ..
                    } => match self.judge_entry(&queue, &id, at_once) {
                        Some(Verdict::Entry { seen, branch }) => self.retire(&id, seen, &branch),
                        _ => Ok(false),
                    },
                    Verdict::Entry { seen, branch } => self.retire(&id, seen, &branch),
                    Verdict::Stays { .. } => Ok(false),
                });
                match done {
                    Ok(true) => moved = true,
                    Ok(false) => {
                        tried.insert(id);
                    }
                    // The kernel sees what has changed since. The next pass judges that anew.
                    Err(Halt::Refused(_)) => {
                        tried.insert(id);
                    }
                    Err(halt) => {
                        self.end::<()>(&format!("{id}: cleaning up"), Err(halt));
                        tried.insert(id);
                    }
                }
            }
            if !moved {
                return Pass::Complete;
            }
        }
    }

    /// Remove the worktree of a goal whose work has landed. True if it is gone.
    fn tidy_worktree(&self, queue: &Queue, id: &str, seen: Stamp) -> Chain<bool> {
        // Removing the worktrees of other goals may have taken long since the judgement. Meanwhile somebody can have
        // committed something, and the worker can have begun with something.
        let Some(goal) = queue.goal(id) else {
            return Ok(false);
        };
        let landed = ask(&self.settings, &[goal]).remove(id);
        let landed = landed.unwrap_or_else(|| Err("no answer".into()));
        let asking = Asking::new(&self.settings, queue);
        let verdict = with_worktree(&asking, goal, landed, false);
        if !matches!(verdict, Verdict::Worktree { .. }) {
            return Ok(false);
        }
        self.need_own_home()?;
        let event = Event::Clean {
            goal: id.into(),
            seen: Some(seen),
        };
        let settled = match self.settle(&event, &mut |_| Ok(())).map_err(Halt::from) {
            // Nothing has begun yet, so there is nothing to tell.
            Err(Halt::Overtaken(_)) => return Ok(false),
            settled => settled?,
        };
        let queue = self.follow(settled)?;
        let goal = queue.goal(id);
        Ok(goal.is_none_or(|goal| goal.text("worktree").is_none()))
    }

    /// End what pefleet has begun for a goal that a person has just taken out of the queue: close the place of its worker,
    /// and remove its worktree if nothing is lost with it. The branch stays, so it does not matter whether it is merged.
    /// Says what has become of both. The goal is gone in any case, so nothing here is a failure.
    ///
    /// `held` is from [`Engine::hold_removal`], from before the goal left the queue. The reports of its workers still have
    /// to be there, because some terminals find a worker by them.
    pub fn leave(&self, goal: &Goal, held: &io::Result<Option<Held>>) {
        if !leaves_something(goal) {
            return;
        }
        let (place, worktree) = (goal.text("workspace"), goal.text("worktree"));
        // If this process dies now, nothing else tells what it has left.
        let ours = worktree.filter(|_| !is_of_a_person(goal));
        let what: Vec<String> = [("place", place), ("worktree", ours)]
            .iter()
            .filter_map(|(what, name)| name.map(|name| format!("its {what} {name}")))
            .collect();
        if !what.is_empty() {
            self.log(&format!("RM {}: ending {}", goal.id(), what.join(" and ")));
        }
        // A person has said that nobody needs the worker, so it does not matter what it does.
        let ended = match place {
            Some(place) => self.close(goal, place),
            None => self.need_no_worker(goal).map(|()| false),
        };
        match (&ended, place) {
            (Ok(true), Some(place)) => say(&format!("Closed the place of its worker: {place}")),
            (Ok(_), _) => {}
            (Err(why), _) => {
                let place = place.map_or(String::new(), |place| format!(" {place}"));
                let look = facts::how_to_look(&self.settings, goal);
                let look = look.map_or(String::new(), |look| format!("\n  To see it: {look}"));
                say(&format!(
                    "The place of its worker{place} was not closed: {why}\n  The worker may still run, and pefleet does not end it any more. Close it yourself{look}"
                ));
            }
        }
        let Some(worktree) = worktree else {
            // Without a worktree, an agent whose place nobody has written down can also be that of another queue.
            let taken = !get(goal.get("adopted"), "agent").is_null();
            if place.is_none()
                && !taken
                && let Ok(Some(why)) = facts::intruder(&self.settings, goal)
            {
                say(&format!("pefleet knows no place of its worker. But {why}"));
            }
            return;
        };
        let because = |why: String| Err(Kept::Because(why));
        let removed = match (held, ended) {
            _ if is_of_a_person(goal) => because(format!("it was {}", taken_over(goal))),
            (Err(error), _) => because(format!("cannot lock its removal: {error}")),
            (_, Err(_)) => because("its worker may still be at work there".into()),
            (Ok(_), Ok(_)) => self.remove_left(goal, Path::new(worktree)),
        };
        say(&match removed {
            Ok(()) => {
                let branch = goal.text("branch");
                let branch = branch.map_or(String::new(), |branch| {
                    format!(". The branch {branch} stays")
                });
                format!("Removed the worktree {worktree}{branch}")
            }
            Err(kept) => stayed(goal, worktree, kept),
        });
    }

    /// Remove the worktree of a goal that is not in the queue any more, unless something would be lost or another goal
    /// is there.
    fn remove_left(&self, goal: &Goal, worktree: &Path) -> Result<(), Kept> {
        let Some(repo) = goal.text("repo") else {
            return Err(Kept::Because(
                "the queue did not name its repository".into(),
            ));
        };
        let (worktrees, left) = (self.settings.worktrees(), setup::left_behind(goal));
        worktrees.removable(Path::new(repo), worktree, &left)?;
        // Closing the place and asking git may have taken a while. Meanwhile somebody can have added a goal, and one with
        // the same ID goes on in this worktree.
        let queue = self.store.read()?;
        let place = real(worktree);
        let is_there = |other: &&Goal| {
            let mut places = other.places();
            other.id() == goal.id() || places.any(|dir| real(Path::new(dir)).starts_with(&place))
        };
        if let Some(other) = queue.goals().iter().find(is_there) {
            return Err(Kept::For(other.id().into()));
        }
        Ok(worktrees.remove(Path::new(repo), worktree, &left)?)
    }

    /// Judge a goal without a worktree anew.
    fn judge_entry(&self, queue: &Queue, id: &str, at_once: bool) -> Option<Verdict> {
        let goal = queue.goal(id)?;
        let landed = ask(&self.settings, &[goal]).remove(id)?;
        let too_early = !at_once && goal.kept_for_now(&self.settings.kernel, now());
        Some(without_worktree(
            &self.settings,
            queue,
            goal,
            landed,
            too_early,
        ))
    }

    /// Delete the branch and take the goal out of the queue, all under one lock. Otherwise somebody could add a goal in
    /// between that builds on this one. True if it has left the queue.
    fn retire(&self, id: &str, seen: Stamp, branch: &Branch) -> Chain<bool> {
        // Not under the lock: this can wait for git.
        self.need_own_home()?;
        let failed = |why| Halt::NoQueue(Fault::write(why));
        let lock = self.lock().map_err(failed)?;
        let Ok(queue) = lock.read() else {
            drop(lock);
            // If it can be read again, the next round tries this anew.
            return self.read().map(|_| false).map_err(Halt::from);
        };
        let Some(goal) = queue.goal(id) else {
            return Ok(false);
        };
        let free = queue.branch_use(goal, &self.settings.kernel) == BranchUse::Free;
        if matches!(branch, Branch::Delete(_)) && !free {
            return Ok(false);
        }
        let mut moved = false;
        let mut problem = None;
        let event = Event::Retire {
            goal: id.into(),
            seen: seen.clone(),
        };
        // The entry is written down first, and the branch goes before the entry: nothing else says what is left.
        let settled = self.settle_in(&lock, &event, &mut |_| {
            let result = files::keep_entry(&self.settings, goal).and_then(|()| match branch {
                Branch::Delete(proof) => {
                    let repo = Path::new(goal.text("repo").unwrap_or_default());
                    let note = format!("pefleet: tidy {id}");
                    self.settings.worktrees().delete_branch(repo, proof, &note)
                }
                Branch::Keep(_) | Branch::Gone => Ok(true),
            });
            match result {
                Ok(true) => Ok(()),
                Ok(false) => {
                    moved = true;
                    Err(Failure::Told("the branch has moved".into()))
                }
                Err(why) => {
                    problem = Some(why.clone());
                    Err(Failure::Told(why))
                }
            }
        });
        drop(lock);
        if let Some(why) = problem {
            let goal = id.into();
            let kept = self.settle(&Event::Keep { goal, seen, why }, &mut |_| Ok(()))?;
            self.follow(kept)?;
            return Ok(false);
        }
        let settled = match settled {
            Err(_) if moved => return Ok(false),
            Err(Refused::Kernel(_)) => return Ok(false),
            settled => settled?,
        };
        match branch {
            Branch::Delete(proof) => {
                let was = proof.commit.get(..12).unwrap_or(&proof.commit);
                let (branch, into) = (&proof.branch, &proof.into);
                self.log(&format!(
                    "TIDY {id}: deleted the branch {branch} (was {was}, in {into})"
                ));
            }
            Branch::Keep(why) => {
                let branch = goal.text("branch").unwrap_or_default();
                self.log(&format!("TIDY {id}: the branch {branch} is kept: {why}"));
            }
            Branch::Gone => {}
        }
        let notes = self.settings.home.join("goals").join(id);
        self.log(&format!(
            "TIDY {id}: removed from the queue. Its notes are in {}",
            notes.display()
        ));
        self.follow(settled)?;
        Ok(true)
    }
}
