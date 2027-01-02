//! Looking up what the kernel asks for ([`Need`]): the state of a worker, its records, its screen, its files.
//!
//! These are facts. Whether a worker that looks busy has settled, whether its declaration counts, and what its
//! silence means are questions for the kernel, so there is no limit and no judgement here.

pub(crate) mod login;
mod repair;

use std::fs;
use std::path::{Path, PathBuf};

use pefleet_kernel::cards::{Asks, Card, Fit, Stop};
use pefleet_kernel::json::{alt, get, items, text};
use pefleet_kernel::text::agent_name;
use pefleet_kernel::{
    Facts, Goal, Need, Queue, Reading, Record, Said, Screen, Status as GoalStatus, Time,
    Transcript, Worker as State,
};
use serde_json::Value;

use crate::cards::{Cards, Place as CardPlace};
use crate::drivers::git::Repo;
use crate::drivers::processes::Processes;
use crate::drivers::{
    self, Arrival, Harness, NoAnswer, Place, Presence, Status, Terminal, Worker, Workspace,
};
use crate::files;
use crate::queues::fingerprint;
use crate::request::{DONE_MARK, HUMAN_MARK, Requests};
use crate::settings::Settings;

/// The stop of a goal at a gate that an answer or a review is for
#[derive(Clone, Copy)]
pub struct At<'a> {
    pub goal: &'a str,
    pub gate: &'a str,
    pub since: Time,
}

/// Is the goal still at the gate, and for the same time?
pub fn is_at(goal: &Goal, at: At) -> bool {
    matches!(goal.status(), GoalStatus::Gate { .. })
        && goal.step_name() == at.gate
        && Stop::of(goal).and_then(|stop| stop.since) == Some(at.since)
}

/// The same, but the goal may also be parked in that step since then. Reviews belong to such a stop too.
pub fn is_stopped_at(goal: &Goal, at: At) -> bool {
    let is_parked = matches!(goal.status(), GoalStatus::Park { .. })
        && goal.step_name() == at.gate
        && Stop::of(goal).and_then(|stop| stop.since) == Some(at.since);
    is_parked || is_at(goal, at)
}

/// The worker of a goal, as the queue describes it
pub struct Handle {
    pub name: String,
    pub place: Place,
}

impl Handle {
    pub fn of(goal: &Goal) -> Handle {
        let text = |key| goal.text(key).map(String::from);
        Handle {
            name: agent_name(goal.id()),
            place: Place {
                pane: text("pane"),
                workspace: text("workspace"),
            },
        }
    }

    pub fn worker(&self) -> Worker<'_> {
        Worker {
            name: &self.name,
            place: &self.place,
        }
    }
}

/// The name of the terminal in which the worker of a goal runs
pub fn backend<'a>(settings: &'a Settings, goal: &'a Goal) -> &'a str {
    goal.text("backend").unwrap_or(&settings.backend)
}

pub fn terminal(settings: &Settings, goal: &Goal) -> Option<Box<dyn Terminal>> {
    settings.terminal(backend(settings, goal))
}

/// The command with which a person gets to see the worker of a goal, if its terminal has one. Asks nobody.
pub fn how_to_look(settings: &Settings, goal: &Goal) -> Option<String> {
    terminal(settings, goal)?.how_to_look(&Handle::of(goal).place)
}

/// For everybody who does not know what to do without an answer
pub const NO_ANSWER: &str = "the terminal does not answer";

/// What the terminal says about the worker. If somebody has written a name into the queue that no terminal has, the
/// worker may still run in the one that was there before.
pub fn presence(settings: &Settings, goal: &Goal) -> Presence {
    let terminal = terminal(settings, goal);
    terminal.map_or(Presence::NoAnswer, |t| t.state(&Handle::of(goal).worker()))
}

/// For an agent that [`presence`] has found: does it belong to the goal as it is now? If not, says which agent is in the
/// way, and it must neither get a request nor a second one beside it.
///
/// A terminal can find an agent by the name that follows from the ID of the goal. After `rm`, another goal can get that ID,
/// and another queue can have it too. What a launch or `adopt` has written down tells them apart: the place of the
/// worker, and where it works. A person can have moved the agent, so one of the two is enough.
pub fn intruder(settings: &Settings, goal: &Goal) -> Result<Option<String>, NoAnswer> {
    let terminal = terminal(settings, goal).ok_or(NoAnswer)?;
    let handle = Handle::of(goal);
    let Some(found) = terminal.namesake(&handle.worker())? else {
        return Ok(None);
    };
    // Without a worktree, other goals work in the same directory, so it counts only if this one had a worker.
    let had_worker = handle.place.pane.is_some() || handle.place.workspace.is_some();
    let workdir = goal.text("workdir").filter(|_| had_worker);
    if let Some(own) = goal.text("worktree").or(workdir) {
        // If nobody knows where the agent works, it is taken for the one that was started here.
        let mut dirs = found.dirs.iter();
        if found.dirs.is_empty() || dirs.any(|dir| is_in(dir, Path::new(own))) {
            return Ok(None);
        }
    }
    let dir = found.dirs.first();
    let dir = dir.map_or(String::new(), |dir| format!(" ({})", dir.display()));
    let who = format!("the agent {} {}{dir}", handle.name, found.place);
    // `clean` leaves an agent that was taken over running, and forgets where it was.
    let was_taken_over = !get(goal.get("adopted"), "agent").is_null();
    Ok(Some(
        match was_taken_over && goal.text("worktree").is_none() {
            true => format!(
                "{who} is still there, but its worktree was removed. Close it or give it another name"
            ),
            false => format!(
                "{who} does not belong to this goal. It may be from a removed goal with the same ID, or from another queue. If nobody needs it, close it"
            ),
        },
    ))
}

/// What a person does after that. At a gate, where an errand has failed, there is nothing to continue.
pub fn then_continue(settings: &Settings, goal: &Goal, why: &str) -> String {
    if goal.has_errand() {
        return why.into();
    }
    let command = settings.command(&format!("continue {}", goal.id()));
    format!("{why}, then: {command}")
}

fn is_in(dir: &Path, place: &Path) -> bool {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.into());
    real(dir).starts_with(real(place))
}

/// The reason why nobody can work on this goal, if its terminal does not exist
pub fn without_terminal(settings: &Settings, goal: &Goal) -> Option<String> {
    let name = backend(settings, goal);
    let missing = settings.terminal(name).is_none();
    missing.then(|| format!("there is no terminal called {name}"))
}

/// See [`Terminal::stranger`]. A terminal that does not exist does not answer.
pub fn stranger(settings: &Settings, goal: &Goal) -> Result<Option<String>, NoAnswer> {
    let terminal = terminal(settings, goal).ok_or(NoAnswer)?;
    terminal.stranger(&Handle::of(goal).worker())
}

/// Why nobody knows what the worker does, after [`Presence::NoAnswer`]
pub fn why_silent(settings: &Settings, goal: &Goal) -> String {
    without_terminal(settings, goal).unwrap_or_else(|| NO_ANSWER.into())
}

/// Where the extensions of a goal run
pub fn dir(settings: &Settings, goal: &Goal) -> PathBuf {
    let here = Value::from(".");
    let dir = alt(goal.get("worktree"), goal.get("workdir"));
    settings
        .cwd
        .join(text(alt(alt(dir, goal.get("cwd")), &here)))
}

/// Is it there? Without it, none of them can run.
pub fn has_dir(settings: &Settings, goal: &Goal) -> bool {
    dir(settings, goal).is_dir()
}

/// The queue for whoever shows it. See [`Queue::without_lost_words`].
pub fn to_show(settings: &Settings, queue: &Queue) -> Queue {
    queue.without_lost_words(|goal| has_dir(settings, goal))
}

/// The record of the session that got the current request
pub fn session(harness: &dyn Harness, goal: &Goal) -> Option<PathBuf> {
    let token = goal.text("token")?;
    let dir = alt(goal.get("workdir"), goal.get("cwd")).as_str()?;
    let known = goal.text("transcript");
    let known = known.filter(|_| goal.get("transcript_token") == token);
    harness.session(Path::new(dir), token, known.map(Path::new))
}

/// What the record of the agent of a goal says about `text`, which was typed into its terminal at `since` or later: a
/// message with the token of the goal if the text has it, or else any message. `None` if its kind of agent cannot tell.
pub fn arrival(harness: &dyn Harness, goal: &Goal, text: &str, since: i64) -> Option<Arrival> {
    let dir = alt(goal.get("workdir"), goal.get("cwd")).as_str()?;
    let mark = request_mark(goal, text);
    harness.arrival(Path::new(dir), mark.as_deref(), since)
}

pub fn request_mark(goal: &Goal, text: &str) -> Option<String> {
    goal.text("token")
        .map(|token| format!("`{token}`"))
        .filter(|mark| text.contains(mark.as_str()))
}

/// For how long the worker has been silent, in seconds. `None` if nobody knows.
pub fn silence(harness: &dyn Harness, queue: &Queue, goal: &Goal, now: Time) -> Option<i64> {
    let last = harness.last_record(&session(harness, goal)?)?;
    Some(goal.silence(last, now, &queue.sleeps()))
}

/// The commit of the branch of a goal, or nothing. The worktree may be on another branch.
pub fn branch_tip(settings: &Settings, goal: &Goal) -> String {
    hear_branch_tip(settings, goal).unwrap_or_default()
}

/// The same. Fails if git gives no answer, for whoever can wait for one.
pub fn hear_branch_tip(settings: &Settings, goal: &Goal) -> Result<String, String> {
    let repo = alt(goal.get("repo"), goal.get("worktree")).as_str();
    let (Some(repo), Some(branch)) = (repo, goal.text("branch")) else {
        return Ok(String::new());
    };
    let repo = Repo {
        git: &settings.git_for_questions(),
        dir: Path::new(repo),
    };
    Ok(repo.hear_branch_tip(branch)?.unwrap_or_default())
}

/// The commit of the work that somebody has to decide about. Fails also if git names none although there is a branch: a git
/// that was killed looks like that, and a card would look old then.
pub fn commit_of_work(settings: &Settings, goal: &Goal) -> Result<String, String> {
    let tip = hear_branch_tip(settings, goal)?;
    match goal.card_branch() {
        Some(branch) if tip.is_empty() => {
            Err(format!("git does not say where the branch {branch} is"))
        }
        _ => Ok(tip),
    }
}

/// The commit that is checked out in the worktree of a goal, or nothing
pub fn head(settings: &Settings, goal: &Goal) -> String {
    let Some(worktree) = goal.text("worktree") else {
        return String::new();
    };
    let repo = Repo {
        git: &settings.git_for_questions(),
        dir: Path::new(worktree),
    };
    repo.commit("HEAD").unwrap_or_default()
}

/// Facts for an explicit proposal. Record the whole family of split branches,
/// including new ones the worker did not mention.
pub fn no_pr_evidence(settings: &Settings, goal: &Goal, plan: &Value) -> Result<Value, String> {
    let dir = files::goal_state_path(settings, goal.id())?;
    if fs::symlink_metadata(&dir).is_ok_and(|m| !m.is_dir()) {
        return Err("Unsafe goal directory".into());
    }
    let mut inputs = serde_json::Map::new();
    for file in plan["files"].as_array().ok_or("Missing evidence list")? {
        let name = file
            .as_str()
            .filter(|s| Path::new(s).file_name().and_then(|n| n.to_str()) == Some(*s))
            .ok_or("Invalid evidence name")?;
        let path = dir.join(name);
        let value = match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Null,
            Ok(meta) if meta.is_file() && meta.len() <= LONGEST => {
                use std::io::Read;
                use std::os::unix::fs::OpenOptionsExt;
                let file = fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    .open(path)
                    .map_err(|e| e.to_string())?;
                let mut bytes = Vec::new();
                file.take(LONGEST + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| e.to_string())?;
                if bytes.len() as u64 > LONGEST {
                    return Err("Evidence too large".into());
                }
                fingerprint(&bytes).into()
            }
            _ => return Err(format!("Cannot read evidence from {name}")),
        };
        inputs.insert(name.into(), value);
    }
    let git = settings.git_for_questions();
    let repo = Repo {
        git: &git,
        dir: Path::new(goal.text("worktree").ok_or("Missing worktree")?),
    };
    let branch = goal.text("branch").ok_or("Missing branch")?;
    let prefix = format!("refs/heads/{branch}-");
    let tips: std::collections::BTreeMap<_, _> = repo
        .refs(&["refs/heads"])
        .ok_or("Cannot read branches")?
        .into_iter()
        .filter(|r| r.name.starts_with(&prefix))
        .map(|r| (r.name, r.commit))
        .collect();
    let current = repo.hear_current_branch()?;
    let changes = repo.changes().ok_or("Cannot check the worktree")?;
    let head = repo.commit("HEAD").ok_or("Cannot read HEAD")?;
    let commit = commit_of_work(settings, goal)?;
    Ok(
        serde_json::json!({"commit":commit,"head":head,"branch":current,"clean":changes==0 && current.is_some(),
        "tips":tips,"inputs":inputs,"artifacts":artifacts(settings,goal)}),
    )
}

/// How many uncommitted changes there are in the worktree of a goal. 0 if they do not matter. Fails if git gives no
/// answer.
pub fn uncommitted(settings: &Settings, goal: &Goal) -> Result<usize, String> {
    let Some(worktree) = goal.text("worktree").filter(|_| settings.require_commit) else {
        return Ok(0);
    };
    let found = settings.worktrees().inspect(Path::new(worktree))?;
    Ok(found.map_or(0, |found| found.uncommitted))
}

/// How many uncommitted changes there are in the worktree of a goal, whether or not the settings want to know. `None` if
/// git does not say. With [`uncommitted`], a failure of git means 0, which is not good enough to open a gate.
pub fn changes(settings: &Settings, goal: &Goal) -> Option<usize> {
    let repo = Repo {
        git: &settings.git_for_questions(),
        dir: Path::new(goal.text("worktree")?),
    };
    repo.changes()
}

/// Fill in one fact. The answers of checks, and whether a prompt has arrived, are not among the facts.
pub fn supply(
    settings: &Settings,
    goal: &Goal,
    need: Need,
    facts: &mut Facts,
) -> Result<(), String> {
    match need {
        Need::Repair => facts.repair = Some(repair::observe(settings, goal).unwrap_or_default()),
        Need::Worker => facts.worker = Some(state(presence(settings, goal))),
        Need::Record => facts.record = Some(record(&*settings.harness_for(goal), goal)),
        Need::Screen => {
            let screen = screen(settings, goal);
            if screen.is_none() {
                // It has answered the question before this one, but an empty screen would say that the worker is
                // not done.
                facts.worker = Some(State::NoAnswer);
            }
            facts.screen = Some(screen.unwrap_or(Screen::Nothing));
        }
        Need::Unmet => {
            let unmet = unmet(settings, goal)?;
            let request = goal.get("no_pr_request");
            if !request.is_null() && unmet.as_ref().is_some_and(Vec::is_empty) {
                match no_pr_evidence(settings, goal, &request["plan"]) {
                    Ok(evidence) => {
                        facts.no_pr = Some(
                            serde_json::json!({"revision":request["revision"],"evidence":evidence}),
                        )
                    }
                    Err(_) => facts.git_silent = true,
                }
            }
            facts.git_silent |= unmet.is_none();
            facts.unmet = Some(unmet.unwrap_or_default());
            let worktree = goal.text("worktree").filter(|_| goal.duty().any_branch);
            facts.branch = worktree.and_then(|worktree| {
                let repo = Repo {
                    git: &settings.git_for_questions(),
                    dir: Path::new(worktree),
                };
                repo.current_branch()
            });
        }
        Need::Quiescence => {
            // Some terminals read by name but look up processes by pane.
            // A person may have moved the worker to a different pane.
            let handle = Handle::of(goal);
            let worker = handle.worker();
            let group = terminal(settings, goal)
                .filter(|t| matches!(t.namesake(&worker), Ok(None)))
                .and_then(|t| t.process_group(&worker))
                .filter(|group| *group > 0);
            let table = Processes::list(&settings.ps());
            let Some((group, table)) = group.zip(table).filter(|(g, t)| t.group_of(*g) == Some(*g))
            else {
                return Err("Cannot verify the worker process group. Leave it parked and inspect its terminal.".into());
            };
            facts.commands = Some(table.started_by(group) > 0);
            facts.uncommitted = Some(
                changes(settings, goal).ok_or("Cannot inspect the worktree. Leave it parked.")?,
            );
            // The terminal may have gone away or started work during the probes.
            facts.worker = Some(state(presence(settings, goal)));
        }
        Need::Commands => facts.commands = Some(commands(settings, goal).unwrap_or(false)),
        Need::Commit => {
            let tip = hear_branch_tip(settings, goal);
            facts.git_silent |= tip.is_err();
            facts.commit = Some(tip.unwrap_or_default());
        }
        Need::Head => facts.head = Some(head(settings, goal)),
        Need::Uncommitted => {
            let found = uncommitted(settings, goal);
            facts.git_silent |= found.is_err();
            facts.uncommitted = Some(found.unwrap_or_default());
        }
        Need::Dir => facts.dir = Some(has_dir(settings, goal)),
        Need::Asks => facts.asks = Some(asks(settings, goal)),
        Need::Check(_) | Need::Arrival | Need::Reviews => {
            return Err(format!("{need:?} is no fact"));
        }
    }
    Ok(())
}

fn state(presence: Presence) -> State {
    match presence {
        Presence::Gone => State::Gone,
        Presence::NoAnswer => State::NoAnswer,
        Presence::Alive { status, .. } => match status {
            Status::Idle => State::Idle,
            Status::Done => State::Done,
            Status::Working => State::Working,
            Status::Blocked => State::Blocked,
            Status::Other(word) => State::Other(word),
        },
    }
}

fn record(harness: &dyn Harness, goal: &Goal) -> Record {
    let found = session(harness, goal).and_then(|session| {
        let background = harness.background(&session);
        let tools = harness.open_calls(&session).join(",");
        let model = harness.awaits_model(&session);
        let said = harness.said(&session).map(|said| match said {
            drivers::Said::Answer { at } => Said::Answer { at },
            drivers::Said::Limit { at, until } => Said::Limit { at, until },
        });
        Some(Transcript {
            tools,
            background: !background.commands.is_empty(),
            finished: background.finished.as_deref().and_then(|text| {
                let mark = declaration(text, goal.id(), goal.text("token")?);
                (mark != Screen::Nothing).then_some(mark)
            }),
            agents: !background.agents.is_empty(),
            model,
            said,
            // After the rest. If the worker goes on in the meantime, the time is new, and nothing looks like a stall.
            last: harness.last_record(&session)?,
            path: session.to_string_lossy().into_owned(),
        })
    });
    found.map_or(Record::None, Record::Found)
}

/// `None` if the terminal does not answer
fn read_screen(settings: &Settings, goal: &Goal) -> Option<String> {
    let Some(terminal) = terminal(settings, goal) else {
        return Some(String::new());
    };
    terminal.read(&Handle::of(goal).worker())
}

/// The last line that the worker has written in the agreed format, with the token of its current request. `None` if
/// the terminal does not answer.
fn screen(settings: &Settings, goal: &Goal) -> Option<Screen> {
    let Some(token) = goal.text("token") else {
        return Some(Screen::Nothing);
    };
    Some(declaration(&read_screen(settings, goal)?, goal.id(), token))
}

fn declaration(screen: &str, id: &str, token: &str) -> Screen {
    let human_mark = format!("{HUMAN_MARK}: {token}");
    let last = |mark: &str| {
        let lines = screen.split('\n').enumerate();
        lines.filter(|(_, line)| line.contains(mark)).last()
    };
    let done = last(&format!("{DONE_MARK}: {id} {token}"));
    let repair = format!("{}: {id} {token}", crate::request::REPAIR_MARK);
    let marked = screen.lines().any(|line| {
        let line = line.trim();
        let line = line
            .strip_prefix("⏺ ")
            .or_else(|| line.strip_prefix("• "))
            .unwrap_or(line);
        line == repair
    });
    if marked && last(&human_mark).is_none() {
        return if done.is_some() {
            Screen::Human {
                human: "Conflicting completion and repair declarations".into(),
                after_done: false,
            }
        } else {
            Screen::Repair
        };
    }
    match (done, last(&human_mark)) {
        (None, None) => Screen::Nothing,
        (Some(_), None) => Screen::Done,
        // If both are there, the later one is what the worker finally meant.
        (Some((done, _)), Some((human, _))) if !marked && done >= human => Screen::Done,
        (done, Some((_, line))) => {
            let reason = line.rsplit(&human_mark).next().unwrap_or_default();
            Screen::Human {
                human: reason.trim_start_matches(' ').chars().take(200).collect(),
                after_done: done.is_some(),
            }
        }
    }
}

/// What there is to read for whoever decides about a goal at its gate
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoundCard {
    /// None, or one for another stop
    Missing,
    /// The next gate needs the question or the statement that nothing is open.
    Questions,
    /// The person has answered one, and nobody has read that. It must not get lost, so no other card can take its place.
    Answered,
    /// One about older work
    Changed,
    Fits,
}

/// A wait cannot hide a park after the work changed or became unreadable.
pub fn waits(
    settings: &Settings,
    queue: &Queue,
    now: pefleet_kernel::Time,
) -> Vec<(Card, pefleet_kernel::cards::until::View)> {
    crate::cards::waiting(settings, queue, now)
        .into_iter()
        .filter(|(c, _)| {
            c.goal.as_deref().is_none_or(|id| {
                queue.goal(id).is_some_and(|goal| {
                    matches!(fit_of(settings, goal, Some(c.clone())), Ok(FoundCard::Fits))
                })
            })
        })
        .collect()
}

/// Asking for a park card would replace the statement needed by accept.
pub fn keeps_questions(settings: &Settings, goal: &Goal) -> bool {
    matches!(goal.status(), GoalStatus::Park { .. }) && asks(settings, goal) != Asks::Unsaid
}

/// The card of a parked goal or one at a gate. Fails if git gives no answer, or if nobody can say where the cards are.
pub fn card_of(settings: &Settings, goal: &Goal) -> Result<FoundCard, String> {
    if keeps_questions(settings, goal) {
        return Ok(FoundCard::Questions);
    }
    fit_of(settings, goal, stored_card(settings, goal)?)
}

/// Fails if nobody can read it.
fn stored_card(settings: &Settings, goal: &Goal) -> Result<Option<Card>, String> {
    let cards = Cards::of(settings.given.as_ref())?;
    cards.look(&CardPlace::of(settings)?.card(goal.id(), true, 0))
}

/// Fails if git gives no answer.
pub(crate) fn fit_of(
    settings: &Settings,
    goal: &Goal,
    card: Option<Card>,
) -> Result<FoundCard, String> {
    let Some(card) = card else {
        return Ok(FoundCard::Missing);
    };
    if card.waiting_answer().is_some() {
        return Ok(FoundCard::Answered);
    }
    // Then nobody has to ask git.
    if card.fit(Some(goal), None, None) == Fit::Over {
        return Ok(FoundCard::Missing);
    }
    let tip = commit_of_work(settings, goal)?;
    let files = artifacts(settings, goal);
    Ok(match card.fit(Some(goal), Some(&tip), Some(&files)) {
        Fit::Now => FoundCard::Fits,
        Fit::Changed => FoundCard::Changed,
        Fit::Over => FoundCard::Missing,
    })
}

/// What is missing of the card that the worker was asked for. Nothing else counts: what is uncommitted can be of the person,
/// and the worker would commit it or take it back if it heard of that.
fn unmet_card(settings: &Settings, goal: &Goal) -> Option<Vec<String>> {
    let stop = match goal.status() {
        GoalStatus::Park { .. } => "the parked goal".into(),
        _ => format!("the gate {}", goal.step_name()),
    };
    let card = match stored_card(settings, goal) {
        Ok(card) => card,
        // Waiting would not help, as it does with git.
        Err(why) => return Some(vec![format!("the card cannot be read: {why}")]),
    };
    Some(match fit_of(settings, goal, card).ok()? {
        FoundCard::Fits | FoundCard::Answered | FoundCard::Questions => Vec::new(),
        FoundCard::Missing => vec![format!("there is no card for {stop}")],
        FoundCard::Changed => vec![format!(
            "the card for {stop} is about older work, so write it again"
        )],
    })
}

/// The same for the answer to a question
fn unmet_answer(settings: &Settings, goal: &Goal) -> Vec<String> {
    let found = || {
        let home = CardPlace::of(settings)?.home.unwrap_or_default();
        Cards::of(settings.given.as_ref())?.talk(&home, goal)
    };
    let errand = text(get(goal.get("errand"), "key"));
    match found() {
        Ok(Some(talk)) if talk.answer_to(&errand).is_some() => Vec::new(),
        Ok(_) => vec!["there is no answer to the question yet".into()],
        Err(why) => vec![why],
    }
}

/// What the worker has said about the gate after its step. If nobody can read it, it has said nothing.
fn asks(settings: &Settings, goal: &Goal) -> Asks {
    let kept = || {
        let cards = Cards::of(settings.given.as_ref())?;
        let place = CardPlace::of(settings)?;
        Ok::<_, String>(cards.kept(&place.card(goal.id(), true, 0)))
    };
    kept().map_or(Asks::Unsaid, |kept| Asks::of(goal, &kept))
}

/// The completion conditions that are not met. `None` if git does not answer.
fn unmet(settings: &Settings, goal: &Goal) -> Result<Option<Vec<String>>, String> {
    match goal.reading() {
        Some(Reading::Card) => return Ok(unmet_card(settings, goal)),
        Some(Reading::Question) => return Ok(Some(unmet_answer(settings, goal))),
        None => {}
    }
    let git = settings.git_for_questions();
    let requests = Requests {
        settings,
        git: &git,
    };
    let artifacts = requests.artifacts(goal)?;
    let dir = alt(goal.get("workdir"), goal.get("cwd"));
    let dir = Path::new(dir.as_str().unwrap_or("."));
    let mut unmet: Vec<String> = artifacts
        .iter()
        .map(|artifact| dir.join(artifact))
        .filter(|path| !path.exists())
        .map(|path| format!("missing artifact: {}", path.display()))
        .collect();
    let question = goal.next_question();
    // With `ask_person`, the goal stops there anyway.
    if question.is_some_and(|gate| goal.stops_for_questions(&gate))
        && asks(settings, goal) == Asks::Unsaid
    {
        unmet.push(format!(
            "you have not said whether a person has to decide something before the work goes on. If so, write the card as the rules of this step describe. If not, run: {}",
            requests.nothing_open(goal)
        ));
    }
    let Some(worktree) = goal.text("worktree").filter(|_| settings.require_commit) else {
        return Ok(Some(unmet));
    };
    let found = match settings.worktrees().inspect(Path::new(worktree)) {
        Ok(Some(found)) => found,
        Ok(None) => return Ok(Some(unmet)),
        Err(_) => return Ok(None),
    };
    // Later goals start from this branch. They cannot see uncommitted changes.
    let branch = goal.text("branch").unwrap_or_default();
    match found.branch {
        None => unmet.push("the worktree is not on any branch (detached HEAD)".into()),
        Some(current) if current != branch && !goal.duty().any_branch => unmet.push(format!(
            "the worktree is not on the branch of the goal ({branch}) but on {current}"
        )),
        Some(_) => {}
    }
    if found.uncommitted > 0 {
        unmet.push(format!("uncommitted changes: {}", found.uncommitted));
    }
    Ok(Some(unmet))
}

/// A file that is longer counts by its size and its time. Nobody reads it before they decide.
pub(crate) const LONGEST: u64 = 4 << 20;

/// The files that the last work step of a goal had to write: how the step names each, and where it is. They need not exist.
pub fn artifact_files(settings: &Settings, goal: &Goal) -> Vec<(String, PathBuf)> {
    // To look for the last work step before a place that does not exist could take for ever.
    if goal.step_idx() > goal.step_count() {
        return Vec::new();
    }
    let last = goal.agent_idxs_before(goal.step_idx() + 1).pop();
    let step = last.and_then(|at| goal.step(at));
    let (Some(step), Ok(state)) = (step, files::goal_state_path(settings, goal.id())) else {
        return Vec::new();
    };
    let dir = alt(goal.get("workdir"), goal.get("cwd"));
    let dir = Path::new(dir.as_str().unwrap_or("."));
    let all = items(get(step.get("done_when"), "artifacts")).iter();
    all.map(|path| {
        let named = text(path);
        let path = named
            .replace("{{state}}", &state.to_string_lossy())
            .replace("{{id}}", goal.id());
        (named, dir.join(path))
    })
    .collect()
}

/// A fingerprint of the files that the last work step of a goal had to write, such as a design. They need not be on its
/// branch, so a commit does not say whether they are still the same. Empty if there are none. Changes nothing, also if the
/// goal has no directory of its own yet.
pub fn artifacts(settings: &Settings, goal: &Goal) -> String {
    let content = |path: &Path| {
        // Not a pipe, for which this would wait
        let about = fs::metadata(path).ok().filter(|about| about.is_file())?;
        if about.len() > LONGEST {
            return Some(format!("{} {:?}", about.len(), about.modified().ok()));
        }
        Some(fingerprint(&fs::read(path).ok()?))
    };
    // Not the whole path, because several can lead to the same directory.
    let all: Vec<String> = artifact_files(settings, goal)
        .iter()
        .map(|(named, path)| format!("{named}\n{}", content(path).unwrap_or_default()))
        .collect();
    match all.is_empty() {
        true => String::new(),
        false => fingerprint(all.join("\n").as_bytes()),
    }
}

/// Is a process alive that the agent started? `None` if that is unknown.
fn commands(settings: &Settings, goal: &Goal) -> Option<bool> {
    let group = terminal(settings, goal)?.process_group(&Handle::of(goal).worker())?;
    Some(Processes::list(&settings.ps())?.started_by(group) > 0)
}

/// Has the current request arrived, as far as the screen or the record shows?
pub fn arrived(settings: &Settings, goal: &Goal) -> bool {
    let Some(token) = goal.text("token") else {
        return false;
    };
    let screen = read_screen(settings, goal).unwrap_or_default();
    screen.contains(&format!("`{token}`")) || session(&*settings.harness_for(goal), goal).is_some()
}
