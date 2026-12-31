//! What `pefleet state` prints: how things are in a queue, as one JSON object. It is for programs that show a queue, so
//! it has everything that they need, and asks no terminal, starts no program and takes no lock. docs/REPORTS.md says
//! what the keys mean, and docs/STABILITY.md promises that this stays so.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::mem;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pefleet_kernel::follow::Next;
use pefleet_kernel::json::{alt, get, items, text};
use pefleet_kernel::limit::UsageLimit;
use pefleet_kernel::past::{Past, Stay};
use pefleet_kernel::text::AT_DIALOG;
use pefleet_kernel::times::{Move, present};
use pefleet_kernel::{Config, ForPerson, ForWhat, Goal, Queue, Status, Time};
use serde_json::{Value, json};

use crate::drivers::{Act, Call, Harness, Mark};
use crate::engine;
use crate::history;
use crate::settings::Settings;
use crate::store::Store;
use crate::{daemon, facts, list, reviews};

/// What a program wants to know besides how things are now
pub struct Ask {
    /// How many seconds of the past
    pub span: i64,
    /// Also for what workers use their tools. These texts can contain secrets.
    pub texts: bool,
}

impl Default for Ask {
    fn default() -> Self {
        Ask {
            span: 3 * HOUR,
            texts: false,
        }
    }
}

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;
/// The number of seconds for each number in `pulse` and in `activity`
const PULSE: i64 = 5;
const MINUTE: i64 = 60;
/// How many events `wire` has
const EVENTS: usize = 100;

/// A time such as `30m`, `3h` or `7d`, in seconds
pub fn span(typed: &str) -> Option<i64> {
    let unit = match typed.chars().next_back()? {
        'm' => MINUTE,
        'h' => HOUR,
        'd' => DAY,
        _ => return None,
    };
    let number: u32 = typed[..typed.len() - 1].parse().ok()?;
    (number > 0).then(|| i64::from(number) * unit)
}

/// After how many seconds to look again for a transcript that nobody has found. This reads all sessions in a directory.
const SEARCH: i64 = 5;

/// What the worker of a goal has done in the last hour, and before that if it is still at the same
#[derive(Default)]
struct Work {
    /// The goal waits for this worker now.
    current: bool,
    acts: Vec<Act>,
    last: Option<Time>,
    /// Where all this comes from, and how far it was read
    session: Option<PathBuf>,
    mark: Mark,
    /// The request for which somebody has looked for the session, and when
    token: Option<String>,
    searched: Time,
}

/// What the workers of all goals have done, by goal. Whoever keeps this reads only what is new the next time.
#[derive(Default)]
pub struct Sessions(BTreeMap<String, Work>);

/// Tells whether a file is still the same.
#[derive(PartialEq)]
struct Stamp {
    file: (u64, u64),
    size: u64,
    changed: (i64, i64),
    // Permission changes can invalidate a successful read without a write.
    metadata_changed: (i64, i64),
}

impl Stamp {
    fn of(path: &Path) -> Option<Stamp> {
        let about = fs::metadata(path).ok()?;
        Some(Stamp {
            file: (about.dev(), about.ino()),
            size: about.size(),
            changed: (about.mtime(), about.mtime_nsec()),
            metadata_changed: (about.ctime(), about.ctime_nsec()),
        })
    }
}

/// The content of a file, as long as the file stays the same
struct Kept<T> {
    stamp: Option<Stamp>,
    content: T,
}

impl<T> Kept<T> {
    fn new(content: T) -> Kept<T> {
        Kept {
            stamp: None,
            content,
        }
    }

    /// Without a new content, there will be another try the next time.
    fn read_again(&mut self, path: &Path, read: impl FnOnce() -> Option<T>) {
        // From before the reading, so that a change meanwhile is noticed the next time.
        let stamp = Stamp::of(path);
        if stamp.is_some() && stamp == self.stamp {
            return;
        }
        let content = read();
        self.stamp = stamp.filter(|_| content.is_some());
        if let Some(content) = content {
            self.content = content;
        }
    }
}

/// The queue, which is only read again when its file has changed
pub struct QueueFile {
    store: Store,
    kept: Kept<Result<Queue, String>>,
}

impl QueueFile {
    pub fn of(settings: &Settings) -> QueueFile {
        QueueFile {
            store: settings.store(),
            kept: Kept::new(Err(String::new())),
        }
    }

    /// The queue, or why it cannot be read
    pub fn read(&mut self) -> Result<&Queue, &String> {
        let store = &self.store;
        self.kept.read_again(&store.path, || Some(store.read()));
        // The next time, the same file may be readable, for example because a disk answers again.
        if self.kept.content.is_err() {
            self.kept.stamp = None;
        }
        self.kept.content.as_ref()
    }
}

/// Looks at one queue again and again. Each look costs little, because what has not changed is not read again. The
/// settings are those from the start, as for a daemon.
pub struct Watcher {
    settings: Settings,
    texts: bool,
    past: Kept<Past>,
    queue: QueueFile,
    sessions: Sessions,
}

impl Watcher {
    /// `texts` as in [`Ask`]
    pub fn new(settings: Settings, texts: bool) -> Watcher {
        Watcher {
            queue: QueueFile::of(&settings),
            settings,
            texts,
            past: Kept::new(Past::default()),
            sessions: Sessions::default(),
        }
    }

    /// How things are now, as [`object`] says it
    pub fn look(&mut self, span: i64) -> Value {
        let settings = &self.settings;
        // Before the queue, so that a goal that moves meanwhile shows where it is, and not where it was.
        let path = history::path(&settings.home);
        self.past
            .read_again(&path, || history::since(&settings.home, 0).ok());
        object(
            settings,
            self.queue.read(),
            &self.past.content,
            daemon::running(&settings.home),
            &mut self.sessions,
            engine::now(),
            &Ask {
                span,
                texts: self.texts,
            },
        )
    }
}

/// `queue` is why it cannot be read otherwise, and `daemon` the PID of the one that runs.
pub fn object(
    settings: &Settings,
    queue: Result<&Queue, &String>,
    past: &Past,
    daemon: Option<i32>,
    sessions: &mut Sessions,
    now: Time,
    ask: &Ask,
) -> Value {
    // What the daemon decides by: the settings may have another limit by now.
    let mut runs = past.runs.iter().rev();
    let run = runs.find(|run| {
        let pid = i32::try_from(run.pid).ok();
        run.to.is_none() && pid.is_some() && pid == daemon
    });
    let moment = crate::asleep::moment(now);
    let mut config = settings.kernel.clone();
    if let Some(limit) = run.and_then(|run| usize::try_from(run.limit).ok()) {
        config.max_parallel = limit;
    }
    let daemon = daemon.map(|pid| {
        json!({"pid": pid, "version": run.and_then(|run| run.version.as_ref()),
            "since": run.map(|run| run.from)})
    });

    let nothing = Queue::from_json(json!({"goals": []})).expect("this is a queue");
    let unreadable = queue.err();
    // The goals of a damaged queue are there all the same: their workers go on, and somebody may have to look for one.
    let damage = queue.ok().and_then(|queue| queue.check_usable().err());
    let problem = unreadable.or(damage.as_ref());
    let queue = &facts::to_show(settings, queue.unwrap_or(&nothing));
    let all = queue.goals();
    let mut before = mem::take(&mut sessions.0);
    for goal in all {
        let work = before.remove(goal.id()).unwrap_or_default();
        let work = work_of(settings, goal, now, ask.texts, work);
        sessions.0.insert(goal.id().into(), work);
    }
    let work: Vec<&Work> = all.iter().map(|goal| &sessions.0[goal.id()]).collect();
    let waits = queue.waits(&config);
    let conditions = crate::reviews::waits(settings, queue, now);
    let goals: Vec<Value> = waits
        .all()
        .zip(&work)
        .map(|((goal, on), work)| {
            let mut value = about(settings, queue, goal, work, &config, moment);
            if let Some((_, view)) = conditions
                .iter()
                .find(|(c, _)| c.goal.as_deref() == Some(goal.id()))
            {
                value["condition"] = json!(view);
                if view.disposition == pefleet_kernel::cards::until::Move::Deferred {
                    value["waits_elsewhere"] = "others".into()
                }
            }
            value["waits_for"] = json!(on);
            value["holds_up"] = json!(waits.holds_up(goal.id()));
            value
        })
        .collect();
    let order: Vec<&str> = queue.order(&config).into_iter().map(Goal::id).collect();
    let acts = || work.iter().flat_map(|work| &work.acts);
    json!({
        "as_of": now,
        "queue": {"name": settings.project_name(), "home": settings.home.to_string_lossy(), "call": settings.call(), "problem": problem,
            "sandbox": settings.sandbox().map(|sandbox| sandbox.dir().to_string_lossy())},
        "daemon": daemon,
        "slots": {"limit": config.max_parallel, "taken": unreadable.is_none().then(|| queue.active())},
        "resources": resources(queue, &config),
        "order": order,
        "focus": queue.focus(),
        "bottleneck": waits.bottleneck(now),
        "disk": queue.shortage().map(|shortage| json!({"path": shortage.path, "limit": shortage.limit,
            "needed": shortage.needed(), "since": shortage.since, "text": shortage.in_words()})),
        "usage_limit": queue.longest_limit().map(|limit| about_limit(&limit, now)),
        "goals": goals,
        "pulse": {"every": PULSE, "counts": counts(acts(), now, PULSE)},
        "quiet_from": (config.stall_secs > 0).then_some(config.stall_secs / 2),
        "history_since": past.since,
        "span": ask.span,
        "trace": trace(queue, past, &config, now, ask.span),
        "done": done(queue, past, now - ask.span.max(DAY)),
        "wire": wire(all, &work, past, now),
    })
}

/// Does anything go on in this queue, or should something? Among several, the others are only in the way.
pub fn is_alive(object: &Value) -> bool {
    let mut goals = object["goals"].as_array().into_iter().flatten();
    !object["daemon"].is_null()
        || !object["queue"]["problem"].is_null()
        || goals.any(|goal| goal["status"] != "done")
}

/// The records of a worker that is at work. Of any other one, only those of the last hour, if there are any. `before` is
/// what was known about this goal.
fn work_of(settings: &Settings, goal: &Goal, now: Time, texts: bool, mut before: Work) -> Work {
    let harness = settings.harness_for(goal);
    let harness = &*harness;
    let current = matches!(goal.status(), Status::Running { .. }) || goal.has_errand();
    let session = if current {
        session_of(harness, goal, now, &mut before)
    } else {
        // Where the daemon has found it. To look for it would take long, and for nearly all of them nothing is new.
        let known = goal.text("transcript").map(PathBuf::from);
        known.filter(|file| changed_since(file, now - HOUR))
    };
    let mut work = Work {
        current,
        token: before.token.take(),
        searched: before.searched,
        ..Work::default()
    };
    let Some(session) = session else {
        return work;
    };
    if before.session.as_ref() == Some(&session) {
        (work.acts, work.last, work.mark) = (before.acts, before.last, before.mark);
    }
    let (mut acts, mut mark) = harness.activity(&session, work.mark.clone(), texts);
    if !mark.is_after(&work.mark) {
        // Another file has the same name now, and what was read before is not in it.
        work.acts.clear();
        (acts, mark) = harness.activity(&session, Mark::default(), texts);
    }
    if mark != work.mark {
        work.last = harness.last_record(&session);
        work.acts.extend(acts);
        work.acts.sort_by_key(|act| act.at);
    }
    // What is older than the last hour only counts if it belongs to the present request.
    let first = goal.int("started_at").min(now - HOUR);
    work.acts.retain(|act| act.at >= first);
    (work.mark, work.session) = (mark, Some(session));
    work
}

/// The transcript of a worker that is at work. The daemon has found it, or else this looks for it, but not every second.
fn session_of(harness: &dyn Harness, goal: &Goal, now: Time, before: &mut Work) -> Option<PathBuf> {
    let is_same = before.token.as_deref() == goal.text("token");
    let told = goal.text("transcript").map(PathBuf::from);
    let told = told.filter(|_| goal.text("transcript_token") == goal.text("token"));
    let mut known = told
        .into_iter()
        .chain(before.session.clone().filter(|_| is_same));
    if let Some(known) = known.find(|known| known.is_file()) {
        return Some(known);
    }
    // The clock can have been set back.
    if is_same && (before.searched..before.searched + SEARCH).contains(&now) {
        return None;
    }
    before.token = goal.text("token").map(String::from);
    before.searched = now;
    facts::session(harness, goal)
}

fn changed_since(file: &Path, time: Time) -> bool {
    let time = UNIX_EPOCH + Duration::from_secs(u64::try_from(time).unwrap_or(0));
    let changed = file.metadata().and_then(|about| about.modified());
    changed.is_ok_and(|changed: SystemTime| changed >= time)
}

/// The number of records in each such part of the last hour. The parts begin at fixed times, so a record stays in its
/// part while time goes on. The last number is for the part that is not over yet.
fn counts<'a>(acts: impl Iterator<Item = &'a Act>, now: Time, every: i64) -> Vec<u32> {
    let mut counts = vec![0; (HOUR / every) as usize];
    for act in acts {
        // Something may have been recorded since the clock was read.
        let back = (now.div_euclid(every) - act.at.div_euclid(every)).max(0);
        if let Some(count) = counts.iter_mut().rev().nth(back as usize) {
            *count += 1;
        }
    }
    counts
}

/// Everything about a goal but what depends on the others
fn about(
    settings: &Settings,
    queue: &Queue,
    goal: &Goal,
    work: &Work,
    config: &Config,
    moment: pefleet_kernel::follow::Moment,
) -> Value {
    let now = moment.wall;
    let step = goal.cur_step();
    let steps = (0..goal.step_count()).filter_map(|i| goal.step(i));
    let steps = steps.map(|step| {
        let resources: Vec<String> = items(step.get("resources")).iter().map(text).collect();
        json!({"name": step.name(), "gate": step.is_gate(), "resources": resources})
    });
    let times = goal.times(now);
    let under_way = times.now.is_some();
    let known = |key| alt(goal.get(key), &Value::Null);
    let has_place = goal.text("pane").is_some() || goal.text("workspace").is_some();
    let worker = (under_way && has_place).then(|| {
        json!({"name": facts::Handle::of(goal).name, "terminal": facts::backend(settings, goal),
            "look": facts::how_to_look(settings, goal)})
    });
    let last = work.last.filter(|_| work.current);
    json!({
        "goal": goal.id(),
        "from": get(goal.get("from"), "url"),
        "fits": goal.get("fits"),
        "theme": goal.theme(),
        "focus_place": queue.place_in_focus(goal),
        "status": goal.get("status"),
        "step": step.map(|step| step.name()),
        "steps": steps.collect::<Vec<_>>(),
        "since": times.now.as_ref().and_then(|now| now.since),
        "done_at": match goal.status() {
            Status::Done { at, .. } => at,
            _ => None,
        },
        "needs_person": needs_person(settings, queue, goal),
        "next_move": next_move(goal, config),
        // Only at the gate itself: a worker at a dialog on an errand needs the person.
        "waits_elsewhere": goal.for_person().filter(|needs| needs.why == ForWhat::Gate)
            .and(goal.waits_elsewhere(config, moment)),
        "waits_for": null,
        "passed": goal.passed(),
        "holds": goal.holds(config.park_holds),
        "holds_up": null,
        "quiet": last.map(|last| goal.silence(last, now, &queue.sleeps())),
        "record_at": last,
        "doing": doing(goal, work),
        "busy_with": busy_with(goal),
        "usage_limit": goal.usage_limit().map(|limit| about_limit(&limit, now)),
        "activity": last.map(|_| counts(work.acts.iter(), now, MINUTE)),
        "times": times,
        "branch": known("branch"),
        "worktree": known("worktree"),
        "target": known("target"),
        "worker": worker,
        "commands": commands(settings, queue, goal, config),
        "diff": diff(goal),
    })
}

/// `again_at` is null once the worker was told to carry on.
fn about_limit(limit: &UsageLimit, now: Time) -> Value {
    json!({"since": limit.since, "until": limit.until, "again_at": limit.again_at, "text": limit.in_words(now)})
}

/// Who has the next move at the gate, as the follower has said last. `null` without one, before its first answer, and if
/// there is nothing to follow
pub fn next_move(goal: &Goal, config: &Config) -> Value {
    let Some(known) = goal.next_move(config) else {
        return Value::Null;
    };
    let Some(next) = known.next else {
        return Value::Null;
    };
    json!({"next": next.word(), "text": known.text, "url": known.url, "since": known.since, "at": known.at})
}

/// What a person can type now to let a goal go on that waits for them. Only what needs nothing else from them, so
/// `reject` is not here, whose feedback nobody else knows. Answering a worker at a dialog is not done with pefleet.
pub fn commands(settings: &Settings, queue: &Queue, goal: &Goal, config: &Config) -> Vec<String> {
    let id = goal.id();
    if goal.at_no_pr() {
        return vec![settings.command("inbox")];
    }
    // pefleet refuses all of them during an errand, and those for a parked goal also during a check.
    let needs = goal.for_person().filter(|needs| needs.errand.is_none());
    let words = match needs.map(|needs| needs.why) {
        // Once there is a review, `approve` says whether it was of this work.
        Some(ForWhat::Gate)
            if goal.needs_review(config)
                && may_have_to_look(goal, config)
                && !reviews::has_finished(settings, goal) =>
        {
            vec!["review"]
        }
        Some(ForWhat::Gate) => vec!["approve"],
        Some(ForWhat::Park | ForWhat::Ready) if goal.check_run().is_some() => vec![],
        Some(why @ (ForWhat::Park | ForWhat::Ready)) => {
            let mut words = vec!["accept"];
            words.retain(|_| why == ForWhat::Ready);
            // Another goal can have its resources by now, if parked goals do not keep them.
            if queue.waiting_on(goal, config).is_empty() {
                words.push("continue");
            }
            words
        }
        Some(ForWhat::Dialog | ForWhat::Watch | ForWhat::Check) | None => vec![],
    };
    let words = words.into_iter();
    words
        .map(|word| settings.command(&format!("{word} {id}")))
        .collect()
}

/// Has the goal come to its gate with another commit than it has started from, and is that not merged yet? As far as the
/// queue knows
fn may_have_to_look(goal: &Goal, config: &Config) -> bool {
    let next = goal.next_move(config).and_then(|known| known.next);
    // Without a target, the refusal of `approve` says what `review` needs.
    if next == Some(Next::Over) || goal.text("target").is_none() {
        return false;
    }
    let reached = get(goal.get("reached"), &goal.step_name());
    let commit = get(reached, "commit").as_str().unwrap_or_default();
    !commit.is_empty() && goal.text("base_commit") != Some(commit)
}

/// The program and its arguments that show what the goal has changed. `null` if the queue does not say where that is
pub fn diff(goal: &Goal) -> Option<[String; 5]> {
    let known = |key| goal.text(key).filter(|text| !text.is_empty());
    let (worktree, branch, target) = (known("worktree")?, known("branch")?, known("target")?);
    let between = format!("{target}...{branch}");
    Some(["git", "-C", worktree, "diff", &between].map(String::from))
}

/// Who has the goal while its worker does not do its step
fn busy_with(goal: &Goal) -> Option<&'static str> {
    if goal.has_errand() {
        return Some("errand");
    }
    let check = goal.check_run();
    check.filter(|check| !check.cancelled).map(|_| "check")
}

/// The call that has no result yet, or else the last one. What came before the present request does not count.
fn doing(goal: &Goal, work: &Work) -> Option<Value> {
    if !work.current {
        return None;
    }
    let asked = goal.int("started_at");
    let calls = work.acts.iter().filter(|act| act.at >= asked);
    let calls = calls.flat_map(|act| act.calls.iter().map(|call| (act.at, call)));
    let calls: Vec<(Time, &Call)> = calls.collect();
    let ended: HashSet<&String> = work.acts.iter().flat_map(|act| &act.results).collect();
    let mut latest = calls.iter().rev();
    let open = latest.find(|(_, call)| !ended.contains(&call.id));
    let (at, call) = open.or(calls.last())?;
    Some(json!({"tool": call.tool, "at": at, "open": open.is_some(), "text": call.text}))
}

/// What a person can do for a goal now, and nobody else. During an errand, that is at most to answer its worker.
fn needs_person(settings: &Settings, queue: &Queue, goal: &Goal) -> Option<Value> {
    let needs = goal.for_person().filter(ForPerson::is_now)?;
    Some(in_words(settings, queue, goal, &needs))
}

/// What only a person can do for a goal, as programs get it
pub fn in_words(settings: &Settings, queue: &Queue, goal: &Goal, needs: &ForPerson) -> Value {
    let about = || list::for_a_person(settings, queue, goal, needs);
    let (why, text) = match needs.why {
        ForWhat::Dialog => ("dialog", Some(AT_DIALOG.into())),
        ForWhat::Gate => ("gate", about()),
        ForWhat::Park => ("park", about()),
        ForWhat::Ready => ("ready", about()),
        ForWhat::Watch => ("watch", about()),
        ForWhat::Check => ("check", stuck_check(goal)),
    };
    // A gate that comes after a dialog is not what the person can decide about.
    let gate = needs.gate.as_ref().filter(|_| needs.why == ForWhat::Gate);
    let name = gate.and_then(|gate| gate.name.as_ref());
    let commit = name.map(|name| {
        let reached = get(goal.get("reached"), name);
        alt(get(reached, "commit"), &Value::Null)
    });
    json!({"why": why, "since": needs.since, "text": text, "gate": name, "commit": commit,
        "quick_decision": gate.is_some_and(|gate| gate.quick),
        "paused_since": gate.and_then(|gate| gate.paused),
        "broken": needs.why == ForWhat::Watch && goal.watchers_only_failed()})
}

/// What to do about a check that does not end
fn stuck_check(goal: &Goal) -> Option<String> {
    let check = goal.running_check().filter(|check| check.stuck)?;
    Some(format!(
        "the check {} has lost its pefleet and does not end. End by hand whatever still uses check-runs/{}.lock",
        check.name, check.run
    ))
}

/// Everything that somebody holds, or that an open goal names
fn resources(queue: &Queue, config: &Config) -> Vec<Value> {
    let all = queue.goals();
    let holds: Vec<(&str, Vec<String>)> = all
        .iter()
        .map(|goal| (goal.id(), goal.holds(config.park_holds)))
        .collect();
    let open = all
        .iter()
        .filter(|goal| !matches!(goal.status(), Status::Done { .. }));
    let named = open.flat_map(|goal| {
        let steps = (0..goal.step_count()).filter_map(|i| goal.step(i));
        let mut names: Vec<String> = items(goal.get("resources")).iter().map(text).collect();
        names.extend(steps.flat_map(|step| {
            let names = items(step.get("resources")).iter().map(text);
            names.collect::<Vec<_>>()
        }));
        names
    });
    let mut names: Vec<String> = named.collect();
    names.extend(holds.iter().flat_map(|(_, names)| names.clone()));
    names.sort();
    names.dedup();
    let held_by = |name: &String| {
        let holders = holds.iter().filter(|(_, names)| names.contains(name));
        holders.map(|(id, _)| *id).collect::<Vec<_>>()
    };
    let resources = names.iter();
    resources
        .map(|name| json!({"name": name, "held_by": held_by(name)}))
        .collect()
}

// --- The past ---------------------------------------------------------------------

/// Where goals were in this time. The queue is right about the present: if it says something else than the history, an
/// older pefleet or a person has moved the goal, and nobody knows when. Then the time in between is missing.
fn trace(queue: &Queue, past: &Past, config: &Config, now: Time, span: i64) -> Vec<Value> {
    let here: Vec<Stay> = queue
        .goals()
        .iter()
        .filter_map(|goal| Stay::of(present(goal, config, now)?))
        .collect();
    let ended = past.stays.iter().filter(|stay| stay.to.is_some());
    let mut stays: Vec<&Stay> = ended.chain(&here).collect();
    stays.retain(|stay| stay.to.is_none_or(|to| to > now - span));
    stays.sort_by_key(|stay| (stay.from, &stay.goal));
    let stays = stays.into_iter().map(|stay| {
        json!({"goal": stay.goal, "step": stay.step, "index": stay.index, "of": stay.of, "gate": stay.gate,
            "resources": stay.resources, "state": stay.state, "from": stay.from, "to": stay.to})
    });
    stays.collect()
}

/// What got done since then. A goal that had to start anew is not done.
fn done(queue: &Queue, past: &Past, start: Time) -> Vec<Value> {
    let mut done: Vec<(Time, &str)> = Vec::new();
    for line in &past.moves {
        match line.event.as_str() {
            "done" => done.push((line.at, &line.goal)),
            "reset" => done.retain(|(_, goal)| *goal != line.goal),
            _ => {}
        }
    }
    // From before the history, or by an older pefleet
    for goal in queue.goals() {
        if let Status::Done { at: Some(at), .. } = goal.status() {
            done.push((at, goal.id()));
        }
    }
    done.retain(|(at, _)| *at >= start);
    done.sort_unstable();
    done.dedup();
    let done = done.into_iter();
    done.map(|(at, goal)| json!({"goal": goal, "at": at}))
        .collect()
}

/// The last things that happened: moves of goals, and calls of workers in the last hour
fn wire(goals: &[Goal], work: &[&Work], past: &Past, now: Time) -> Vec<Value> {
    let mut events: Vec<(Time, Value)> = Vec::new();
    // `start` follows on `launch` and says the same to somebody who looks at the queue.
    let moves = past.moves.iter().filter(|line| line.event != "launch");
    let moves: Vec<&Move> = moves.collect();
    for line in &moves[moves.len().saturating_sub(EVENTS)..] {
        let event = json!({"at": line.at, "goal": line.goal, "event": line.event, "step": line.step, "tool": null, "text": null});
        events.push((line.at, event));
    }
    for (goal, work) in goals.iter().zip(work) {
        for act in work.acts.iter().filter(|act| act.at >= now - HOUR) {
            for call in &act.calls {
                let event = json!({"at": act.at, "goal": goal.id(), "event": "tool", "step": null, "tool": call.tool, "text": call.text});
                events.push((act.at, event));
            }
        }
    }
    events.sort_by_key(|(at, _)| *at);
    let first = events.len().saturating_sub(EVENTS);
    events.drain(first..).map(|(_, event)| event).collect()
}
