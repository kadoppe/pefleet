//! Verdicts on gates from outside. A review tool or any other program puts a JSON file into the directory for
//! verdicts, and the next round applies it like the commands `approve` and `reject`. `inbox` also sends the question that a
//! person asks the worker in this way, like the command `ask`. That one is not promised to others.
//!
//! Each file is claimed with a rename first, so that a daemon and a `tick` running at the same time do not
//! apply one verdict twice. Applied files move to `applied/`, the others to `ignored/` along with the reason. If a
//! process ends while it has one, the next round of another one puts the file back. The verdict may have been applied
//! by then, and the goal is not at that stop any more. So the rules refuse it the second time. After a question, the goal
//! is still there, and the rules take the same words for the same question.

pub(crate) mod proposal;

use std::cmp::Reverse;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process;

use pefleet_kernel::event::{INBOX, Stop, UNKNOWN};
use pefleet_kernel::json::Map;
use pefleet_kernel::review::Change;
use pefleet_kernel::{Event, Kind, Need, Origin, Queue, Refusal, Time, decide};
use serde_json::{Deserializer, Value, json};

use crate::chain::{Chain, Halt, contain};
use crate::drivers::git::is_full;
use crate::engine::{Engine, local_time, now};
use crate::facts::{self, At};
use crate::files::{TAKING, claimed_by};
use crate::reviews;
use crate::store::{self, is_alive};

/// Stops with an approval or rejection still waiting, including a file claimed by a round.
/// Read only the files that the daemon would read. A question is no verdict.
pub fn pending(dir: &Path) -> Vec<(String, Stop)> {
    names_in(dir)
        .filter_map(|name| {
            let path = dir.join(&name);
            let original = claimed_by(&name).map_or(name.as_str(), |(_, file)| file);
            if original.starts_with('.') || !original.ends_with(".json") || !path.is_file() {
                return None;
            }
            match read(&path, original).ok()? {
                Event::Approve {
                    goal,
                    stop: Some(stop),
                    ..
                }
                | Event::Reject {
                    goal,
                    stop: Some(stop),
                    ..
                } => Some((goal, stop)),
                _ => None,
            }
        })
        .collect()
}

/// Process all verdicts in the directory.
pub fn apply(engine: &Engine) {
    engine.end("processing verdicts", contain(|| apply_all(engine)));
}

fn apply_all(engine: &Engine) -> Chain<()> {
    let dir = &engine.settings.verdicts;
    put_back_left(engine, dir);
    let mut names: Vec<String> = names_in(dir)
        .filter(|name| name.ends_with(".json") && !name.starts_with('.'))
        .filter(|name| dir.join(name).is_file())
        .collect();
    names.sort();
    for name in names {
        if engine.is_over() {
            return Err(Halt::Stopped);
        }
        apply_one(engine, dir, &name)?;
    }
    Ok(())
}

fn names_in(dir: &Path) -> impl Iterator<Item = String> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries.filter_map(|entry| entry.file_name().into_string().ok())
}

/// The name of a file while a process has it
fn claim(dir: &Path, pid: u32, name: &str) -> PathBuf {
    dir.join(format!("{TAKING}{pid}.{name}"))
}

/// Put back what a process had when it ended. This one applies one verdict after the other, so at this moment a claim
/// with its own number is a leftover too.
fn put_back_left(engine: &Engine, dir: &Path) {
    let own = process::id();
    let is_gone = |pid: u32| pid == own || i32::try_from(pid).is_ok_and(|pid| !is_alive(pid));
    let files: Vec<String> = names_in(dir).collect();
    let left = files.iter().filter_map(|file| claimed_by(file));
    let mut left: Vec<(u32, &str)> = left.filter(|(pid, _)| is_gone(*pid)).collect();
    // Its own first, because the others get such a name in between.
    // Then the newest, which counts if several have the same name.
    let written = |pid, name| {
        claim(dir, pid, name)
            .metadata()
            .and_then(|it| it.modified())
            .ok()
    };
    left.sort_by_cached_key(|(pid, name)| (*pid != own, Reverse(written(*pid, name))));
    for (pid, name) in left {
        let (file, claimed) = (dir.join(name), claim(dir, own, name));
        // Only one process succeeds with this. The others do not touch the claim of a process that lives.
        if pid != own && fs::rename(claim(dir, pid, name), &claimed).is_err() {
            continue;
        }
        if file.exists() {
            ignore(
                engine,
                &claimed,
                name,
                "there is a newer verdict with this name",
            );
        } else if fs::rename(&claimed, &file).is_ok() {
            engine.log(&format!(
                "WARN the verdict {name} is taken up again: the process {pid} ended while it had it"
            ));
        }
    }
}

fn apply_one(engine: &Engine, dir: &Path, name: &str) -> Chain<()> {
    let file = dir.join(name);
    if has_to_wait(engine, &file, name)? {
        return Ok(());
    }
    let claimed = claim(dir, process::id(), name);
    if fs::rename(&file, &claimed).is_err() {
        return Ok(()); // Another process has it.
    }
    // There may be a newer one by now, which then counts.
    let put_back = || !file.exists() && fs::rename(&claimed, &file).is_ok();
    let event = read_timed(&claimed, name).map_err(Halt::Refused);
    let settled = event.and_then(
        |Timed {
             mut event,
             saved,
             answers,
             target,
         }| {
            let queue = engine.read()?;
            match &mut event {
                // Without a comparison, a rejection does not wait for git.
                Event::Reject {
                    goal, stop, commit, ..
                } if !names_commit(stop.as_ref()) => {
                    let goal = queue.goal(goal);
                    *commit = goal.map_or(String::new(), |goal| {
                        facts::branch_tip(&engine.settings, goal)
                    });
                }
                Event::Approve { goal, commit, .. } | Event::Reject { goal, commit, .. } => {
                    if let Some(goal) = queue.goal(goal) {
                        *commit =
                            facts::hear_branch_tip(&engine.settings, goal).map_err(|why| {
                                engine.log(&format!("WARN the verdict {name} has to wait: {why}"));
                                let (kind, text) = (Kind::Wait, why);
                                Halt::Refused(Refusal { kind, text })
                            })?;
                    }
                }
                _ => {}
            }
            // Only if the kernel asks for it, because this takes git, and perhaps a helper.
            let asked = decide(&queue, &event, &engine.settings.kernel, now()).err();
            if asked.is_some_and(|refusal| refusal.kind == Kind::Need(Need::Reviews))
                && let Event::Approve {
                    goal,
                    reviews,
                    stop,
                    ..
                } = &mut event
                && let Some(goal) = queue.goal(goal)
            {
                let known =
                    reviews::for_revision(&engine.settings, goal, names_commit(stop.as_ref()));
                if known.change == Change::Silent {
                    engine.log(&format!(
                        "WARN the verdict {name} has to wait: git does not answer"
                    ));
                }
                *reviews = Some(known);
            }
            // Whatever else is against it goes first.
            if has_other_files(engine, &queue, &event, &claimed)
                && decide(&queue, &event, &engine.settings.kernel, now()).is_ok()
            {
                let text =
                    "a file that the last step had to write, such as a design, has changed since"
                        .into();
                let kind = Kind::No;
                return Err(Halt::Refused(Refusal { kind, text }));
            }
            use pefleet_kernel::queue::AnswerRoute;
            let route = if answers {
                AnswerRoute::WorkerAnswer
            } else {
                AnswerRoute::Inbox
            };
            let source = saved.map(|at| crate::engine::AnswerSource::Inbox(at, route));
            let settled = if let Some(target) = target {
                let stale = || {
                    Halt::Refused(Refusal {
                        kind: Kind::No,
                        text: proposal::STALE.into(),
                    })
                };
                let (Event::Approve { goal, commit, .. } | Event::Reject { goal, commit, .. }) =
                    &event
                else {
                    return Err(stale());
                };
                // Review lookups may have taken time. Probe again, then never wait
                // for either lock with evidence from before another writer.
                let later = |why: String| {
                    Halt::Refused(Refusal {
                        kind: Kind::Wait,
                        text: why,
                    })
                };
                let s = &engine.settings;
                let g = queue.goal(goal).ok_or_else(stale)?;
                let cards = crate::cards::Cards::of(s.given.as_ref()).map_err(later)?;
                let home = crate::queues::home_of(s).map_err(|_| stale())?;
                let home = home.to_str().ok_or_else(stale)?;
                if facts::hear_branch_tip(s, g).map_err(later)? != *commit {
                    return Err(stale());
                }
                let seen = proposal::snapshot(&engine.settings, &queue, goal, commit.clone())
                    .filter(|seen| seen.target == target)
                    .ok_or_else(stale)?;
                let lock = engine.lock_now().map_err(later)?;
                let _held = cards.lock(|| true).map_err(later)?;
                let before = lock.read().map_err(crate::engine::Refused::Unreadable)?;
                if !seen.current(&before)
                    || proposal::card_revision(&cards, home, g, commit, &seen.files)
                        != Some(seen.card)
                {
                    return Err(stale());
                }
                engine.settle_inbox_in(&lock, &event, saved.flatten())?
            } else {
                engine.settle_answer(&event, source)?
            };
            match &event {
                Event::Approve { goal, by, .. } | Event::Reject { goal, by, .. }
                    if by.source == INBOX =>
                {
                    if let Some(revision) = fs::read(&claimed)
                        .ok()
                        .and_then(|s| serde_json::from_slice::<Value>(&s).ok())
                        .and_then(|v| v["card_revision"].as_str().map(String::from))
                    {
                        crate::cards::applied(&engine.settings, goal, &revision);
                    }
                }
                _ => {}
            }
            Ok(settled)
        },
    );
    match settled {
        Ok(settled) => {
            let _ = fs::rename(&claimed, place_for(dir, "applied", name));
            engine.follow(settled)?;
        }
        // An errand has started after we looked, or git does not answer.
        Err(Halt::Refused(refusal)) if refusal.kind == Kind::Wait && put_back() => {}
        Err(Halt::Refused(refusal)) => ignore(engine, &claimed, name, &refusal.text),
        Err(halt) => {
            // Nothing was decided, for example because another goal is damaged. It counts once that is repaired.
            put_back();
            return Err(halt);
        }
    }
    Ok(())
}

/// Is this a yes from `inbox` that was given for other files than those that are there now? They need not be on the branch,
/// so the commit says nothing about them. An errand can have changed them since, for example.
fn has_other_files(engine: &Engine, queue: &Queue, event: &Event, file: &Path) -> bool {
    let Event::Approve { goal, .. } = event else {
        return false;
    };
    let verdict: Option<Value> = fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let seen = verdict.as_ref().and_then(|verdict| verdict[FILES].as_str());
    let (Some(seen), Some(goal)) = (seen, queue.goal(goal)) else {
        return false;
    };
    facts::artifacts(&engine.settings, goal) != seen
}

/// Is this an approval for the current stop of a goal whose worker is on an errand? It has to wait, because the
/// errand may still change what was approved.
fn has_to_wait(engine: &Engine, file: &Path, name: &str) -> Chain<bool> {
    let queue = engine.read()?;
    let Ok(event) = read(file, name) else {
        return Ok(false);
    };
    let decision = decide(&queue, &event, &engine.settings.kernel, now());
    Ok(decision.is_err_and(|refusal| refusal.kind == Kind::Wait))
}

/// The reason is there before the answer is, so whoever finds the answer finds both, also if this process ends in
/// between. The next round then takes the answer up again, and a reason without an answer says nothing to anybody.
/// If the reason cannot be written, the answer goes there all the same, because it would come back each round.
fn ignore(engine: &Engine, claimed: &Path, name: &str, why: &str) {
    let to = place_for(&engine.settings.verdicts, "ignored", name);
    let _ = fs::write(format!("{}.reason", to.display()), format!("{why}\n"));
    let _ = fs::rename(claimed, &to);
    engine.log(&format!("VERDICT ignored: {name} ({why})"));
}

/// Where a file goes that is dealt with. The directory is there afterwards.
fn place_for(dir: &Path, place: &str, name: &str) -> PathBuf {
    let time = local_time(now()).replace(['-', ':'], "").replace(' ', "-");
    let place = dir.join(place);
    let _ = fs::create_dir_all(&place);
    place.join(format!("{time}-{name}"))
}

/// What a file says, still without the commit, or why it counts for nothing
fn read(file: &Path, name: &str) -> Result<Event, Refusal> {
    read_timed(file, name).map(|timed| timed.event)
}

struct Timed {
    event: Event,
    saved: Option<Option<Time>>,
    answers: bool,
    target: Option<String>,
}

fn read_timed(file: &Path, name: &str) -> Result<Timed, Refusal> {
    let bytes = fs::read(file).unwrap_or_default();
    let documents = Deserializer::from_slice(store::without_mark(&bytes)).into_iter::<Value>();
    let documents: Vec<Value> = documents.collect::<Result<_, _>>().unwrap_or_default();
    let verdict = match documents.as_slice() {
        [Value::Object(verdict)] => understand(verdict, name).and_then(|event| {
            let saved = saved_at(verdict, name, &event);
            let target = match verdict.get("verdict").and_then(Value::as_str) {
                Some("proposal-approve" | "proposal-reject") => {
                    if saved.flatten().is_none()
                        || !verdict.get("commit").is_some_and(Value::is_string)
                        || !verdict.get(FILES).is_some_and(Value::is_string)
                        || verdict.contains_key("to")
                    {
                        return Err("incomplete local confirmation");
                    }
                    Some(
                        verdict
                            .get("proposal_target")
                            .and_then(Value::as_str)
                            .filter(|s| s.len() == 64)
                            .ok_or("missing proposal target")?
                            .to_owned(),
                    )
                }
                _ => None,
            };
            Ok(Timed {
                event,
                saved,
                answers: answers_questions(verdict),
                target,
            })
        }),
        _ => Err("not a single JSON object"),
    };
    verdict.map_err(|why| Refusal {
        kind: Kind::No,
        text: why.into(),
    })
}

enum Verdict {
    Approve,
    Reject,
    /// Only `inbox` writes this one, and it is not promised.
    Ask,
}

fn understand(verdict: &Map, name: &str) -> Result<Event, &'static str> {
    let at = |key: &str| verdict.get(key).unwrap_or(&Value::Null);
    let needed = |key: &str, why| at(key).as_str().map(String::from).ok_or(why);
    let optional = |key: &str, why| match at(key) {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text.clone())),
        _ => Err(why),
    };
    let goal = needed("goal", "goal is missing")?;
    let gate = needed("gate", "gate is missing")?;
    if !at("since").is_number() {
        return Err("since is missing");
    }
    let verdict = match at("verdict").as_str() {
        Some("approve" | "proposal-approve") => Verdict::Approve,
        Some("reject" | "proposal-reject") => Verdict::Reject,
        Some("ask") => Verdict::Ask,
        _ => return Err("verdict is neither approve nor reject"),
    };
    let feedback = at("feedback")
        .as_str()
        .filter(|text| !text.trim().is_empty());
    match verdict {
        Verdict::Reject if feedback.is_none() => return Err("reject without feedback"),
        Verdict::Ask if feedback.is_none() => return Err("ask without a question"),
        _ => {}
    }
    let to = optional("to", "to is not a string")?;
    let source = optional("source", "source is not a string")?;
    let commit = optional("commit", "commit is not a string")?;
    if commit.as_deref().is_some_and(|commit| !is_full(commit)) {
        return Err("commit is not the full name of a commit, in lower case");
    }
    let by = Origin {
        source: source.unwrap_or_else(|| UNKNOWN.into()),
        via: format!("verdict:{name}"),
    };
    let since = at("since").clone();
    let stop = Some(Stop {
        gate,
        since,
        commit,
    });
    Ok(match verdict {
        Verdict::Approve => Event::Approve {
            goal,
            seen: None,
            by,
            text: String::new(),
            stop,
            commit: String::new(),
            reviews: None,
            whole_issue: None,
            without_review: false,
        },
        Verdict::Ask => Event::AskWorker {
            goal,
            seen: None,
            text: feedback.unwrap_or_default().into(),
            by,
            stop,
        },
        Verdict::Reject => Event::Reject {
            goal,
            text: feedback.unwrap_or_default().trim_end_matches('\n').into(),
            to,
            by,
            stop,
            commit: String::new(),
        },
    })
}

fn names_commit(stop: Option<&Stop>) -> bool {
    stop.is_some_and(|stop| stop.commit.is_some())
}

// --- What the person answers in `inbox` ---------------------------------------------

/// The key with the fingerprint of the files that the person has seen. Only `inbox` writes it, and it is not promised.
const FILES: &str = "inbox_files";
/// The key with what the person has typed as an answer to the questions of a worker, without what stands below it for the
/// worker. Only `inbox` writes it, and it is not promised either.
const TYPED: &str = "inbox_text";
/// The key for how many comments of a review go along, in words for the person. As private as the others
const REVIEWED: &str = "inbox_review";
/// The key that says that what was typed is no answer to questions. Only next to [`REVIEWED`]
const CHANGES: &str = "inbox_changes";

/// What the person says yes to: the commit, if the goal has a branch, and the fingerprint of the files of its last step
pub struct Seen<'a> {
    pub commit: Option<&'a str>,
    pub files: &'a str,
}

/// What goes to the worker. After the first two, the goal leaves its gate.
pub enum Back<'a> {
    /// What has to change
    Change(&'a str),
    /// The answer to its questions, and those once more, because a new worker does not know them
    Answer { typed: &'a str, asked: &'a str },
    /// Something to answer, and not to do
    Question(&'a str),
}

/// The comments of finished reviews, which go back together with what the person has typed
pub struct Reviewed<'a> {
    /// For the worker
    pub comments: &'a str,
    /// For the person, such as "12 lines from your review in crit"
    pub how_much: &'a str,
}

/// The file with the answer for this stop. There is one for each, so nobody can say yes and no to the same one. An ID has no
/// dot or slash in it.
fn file_of(at: At) -> String {
    crate::files::inbox_verdict(at.goal, at.since)
}

/// What an answer from `inbox` does
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    Approves,
    Rejects,
    /// The worker had questions, so the text is no rejection.
    Answers,
    /// It asks the worker something.
    Asks,
}

/// An answer from `inbox`, as its file says it
#[derive(Debug, PartialEq)]
pub struct Own {
    pub does: Does,
    /// What the person has typed
    pub text: String,
    /// How many comments of a review went along, in words. `None` if there were none
    pub reviewed: Option<String>,
    /// The review tool in which the person has finished, if that has sent the goal back, and no key in `inbox`
    pub tool: Option<String>,
    /// When it was written. The file keeps this time wherever it goes.
    pub at: Time,
}

/// What has become of it
#[derive(Debug, PartialEq)]
pub enum Fate {
    /// A round has still to come.
    Waiting,
    /// A process has it at this moment.
    Taken,
    /// It did not count, for this reason.
    Ignored(String),
}

/// The names of the files at one moment. The directory of a queue that is in use for long has many.
pub struct Files<'a> {
    dir: &'a Path,
    waiting: Vec<String>,
    ignored: Vec<String>,
}

impl Files<'_> {
    pub fn of(dir: &Path) -> Files<'_> {
        Files {
            dir,
            waiting: names_in(dir).collect(),
            ignored: names_in(&dir.join("ignored")).collect(),
        }
    }

    /// The answer for this stop that has still to be applied
    pub fn waiting(&self, at: At) -> Option<(Own, Fate)> {
        let name = file_of(at);
        if self.waiting.contains(&name)
            && let Some(own) = own(&self.dir.join(&name))
        {
            return Some((own, Fate::Waiting));
        }
        let is_claim = |file: &&String| claimed_by(file).is_some_and(|(_, of)| of == name);
        let claim = self.waiting.iter().find(is_claim)?;
        Some((own(&self.dir.join(claim))?, Fate::Taken))
    }

    /// The latest answer for this stop that did not count
    pub fn ignored(&self, at: At) -> Option<(Own, Fate)> {
        let name = file_of(at);
        // Before the name is the time, such as 20261215-140210, as `place_for` writes it.
        let is_it = |file: &&String| {
            let (time, of) = file.split_at_checked(16).unwrap_or_default();
            of == name && time.ends_with('-')
        };
        let files = self.ignored.iter().filter(is_it);
        let files = files.map(|file| self.dir.join("ignored").join(file));
        let found = files.filter_map(|file| Some((own(&file)?, file)));
        let (own, file) = found.max_by_key(|(own, _)| own.at)?;
        let why = fs::read_to_string(format!("{}.reason", file.display()));
        Some((own, Fate::Ignored(why.unwrap_or_default().trim().into())))
    }
}

fn answers_questions(verdict: &Map) -> bool {
    verdict.get(TYPED).is_some_and(Value::is_string)
        && verdict.get(CHANGES) != Some(&Value::Bool(true))
}

fn own(file: &Path) -> Option<Own> {
    let at = fs::metadata(file).ok()?.mtime();
    let verdict: Value = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    let typed = verdict[TYPED].as_str();
    let text = typed.or(verdict["feedback"].as_str());
    Some(Own {
        does: match verdict["verdict"].as_str() {
            Some("approve" | "proposal-approve") => Does::Approves,
            Some("ask") => Does::Asks,
            _ if verdict.as_object().is_some_and(answers_questions) => Does::Answers,
            _ => Does::Rejects,
        },
        text: text.unwrap_or_default().into(),
        reviewed: verdict[REVIEWED].as_str().map(String::from),
        tool: (verdict["source"].as_str())
            .filter(|source| *source != INBOX)
            .map(String::from),
        at,
    })
}

/// Write the answer of the person for this stop. With `Ok`, it is a yes to this work, and with `Err`
/// the text goes to its worker. The caller has made sure that nobody else answers in `inbox` at this moment.
pub fn put(
    dir: &Path,
    at: At,
    answer: Result<Seen, Back>,
    reviewed: Option<&Reviewed>,
    revision: Option<&str>,
    proposal: Option<(&str, &str, &str)>,
) -> Result<Own, String> {
    let mut verdict = json!({"source": INBOX,"inbox_saved_at":now()});
    if let Some(id) = revision.filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        verdict["card_revision"] = id.into();
    }
    match answer {
        Ok(seen) => {
            verdict["verdict"] = "approve".into();
            verdict[FILES] = seen.files.into();
            if let Some(commit) = seen.commit {
                verdict["commit"] = commit.into();
            }
        }
        Err(back) => {
            let word = match back {
                Back::Question(_) => "ask",
                Back::Change(_) | Back::Answer { .. } => "reject",
            };
            verdict["verdict"] = word.into();
            let comments = reviewed.map_or(String::new(), |it| format!("\n\n{}", it.comments));
            if let Some(reviewed) = reviewed {
                verdict[REVIEWED] = reviewed.how_much.into();
            }
            verdict["feedback"] = match back {
                Back::Change(text) if reviewed.is_some() => {
                    verdict[TYPED] = text.into();
                    verdict[CHANGES] = true.into();
                    format!("{text}{comments}").trim_start().into()
                }
                Back::Change(text) | Back::Question(text) => text.into(),
                Back::Answer { typed, asked } => {
                    verdict[TYPED] = typed.into();
                    format!("{typed}{comments}{asked}").trim_start().into()
                }
            };
        }
    }
    if let Some((target, commit, files)) = proposal {
        verdict["verdict"] = match verdict["verdict"].as_str() {
            Some("approve") => "proposal-approve",
            Some("reject") => "proposal-reject",
            _ => return Err(proposal::STALE.into()),
        }
        .into();
        verdict["proposal_target"] = target.into();
        verdict["commit"] = commit.into();
        verdict[FILES] = files.into();
    }
    write(dir, at, verdict)
}

/// Send the goal back because the person has finished a review with comments in this tool. It only counts for the commit
/// that they have seen, if there is one. Otherwise like [`put`].
pub fn put_review(
    dir: &Path,
    at: At,
    tool: &str,
    commit: Option<&str>,
    reviewed: &Reviewed,
) -> Result<Own, String> {
    let mut verdict = json!({
        "source": tool, "verdict": "reject", "feedback": reviewed.comments,
        TYPED: "", CHANGES: true, REVIEWED: reviewed.how_much,
    });
    if let Some(commit) = commit {
        verdict["commit"] = commit.into();
    }
    write(dir, at, verdict)
}

fn write(dir: &Path, at: At, mut verdict: Value) -> Result<Own, String> {
    if Files::of(dir).waiting(at).is_some() {
        return Err("It has an answer already.".into());
    }
    verdict["goal"] = at.goal.into();
    verdict["gate"] = at.gate.into();
    verdict["since"] = at.since.into();
    let file = dir.join(file_of(at));
    // No round looks at a name like this.
    let new = dir.join(format!(".new.{}.{}", process::id(), file_of(at)));
    let write = || {
        fs::create_dir_all(dir)?;
        let mut options = OpenOptions::new();
        let options = options.create(true).write(true).truncate(true).mode(0o600);
        options
            .open(&new)?
            .write_all(format!("{verdict}\n").as_bytes())?;
        // From before the last step, because a round can take the file at once.
        let written = own(&new).ok_or(ErrorKind::InvalidData)?;
        fs::rename(&new, &file)?;
        Ok(written)
    };
    write().map_err(|error: std::io::Error| {
        let _ = fs::remove_file(&new);
        format!("cannot write {}: {error}", file.display())
    })
}

/// Take back the answer for this stop, if it is still the one from this time. A round claims the file with a rename, so
/// only one of the two can have it. The caller has made sure of the same as for [`put`].
pub fn take_back(dir: &Path, at: At, given_at: Time) -> Result<(), String> {
    const LATE: &str = "Too late: pefleet has it already.";
    match Files::of(dir).waiting(at) {
        Some((own, Fate::Waiting)) if own.at == given_at => {}
        Some((_, Fate::Waiting)) => {
            return Err("There is another answer now. Look at that first.".into());
        }
        _ => return Err(LATE.into()),
    }
    let file = dir.join(file_of(at));
    fs::remove_file(&file).map_err(|error| match error.kind() {
        ErrorKind::NotFound => LATE.into(),
        _ => format!("cannot remove {}: {error}", file.display()),
    })
}

/// None for a decision from elsewhere. An older inbox verdict has no save time.
fn saved_at(verdict: &Map, name: &str, event: &Event) -> Option<Option<Time>> {
    let (Event::Approve {
        goal,
        by,
        stop: Some(stop),
        ..
    }
    | Event::Reject {
        goal,
        by,
        stop: Some(stop),
        ..
    }) = event
    else {
        return None;
    };
    if by.source != INBOX
        || name
            != file_of(At {
                goal,
                gate: &stop.gate,
                since: stop.since.as_i64()?,
            })
    {
        return None;
    }
    Some(verdict.get("inbox_saved_at").and_then(Value::as_i64))
}

pub(crate) fn waiting_time(dir: &Path) -> impl Fn(At<'_>) -> Option<Option<Time>> + '_ {
    let names: Vec<_> = names_in(dir).collect();
    move |at| {
        let file = file_of(at);
        let mut matching = names
            .iter()
            .filter(|name| **name == file || claimed_by(name).is_some_and(|(_, n)| n == file));
        let name = matching.next()?;
        if matching.next().is_some() {
            return Some(None);
        }
        let path = dir.join(name);
        if !path.is_file() {
            return Some(None);
        }
        let Ok(Timed { event, saved, .. }) = read_timed(&path, &file) else {
            return Some(None);
        };
        match &event {
            Event::Approve {
                stop: Some(stop),
                by,
                ..
            }
            | Event::Reject {
                stop: Some(stop),
                by,
                ..
            } if by.source == INBOX && stop.gate == at.gate && stop.since == at.since => saved,
            _ => None,
        }
    }
}
