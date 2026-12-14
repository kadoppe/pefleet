//! Verdicts on gates from outside. A review tool or any other program puts a JSON file into the directory for
//! verdicts, and the next round applies it like the commands `approve` and `reject`.
//!
//! Each file is claimed with a rename first, so that a daemon and a `tick` running at the same time do not
//! apply one verdict twice. Applied files move to `applied/`, the others to `ignored/` along with the reason. If a
//! process ends while it has one, the next round of another one puts the file back. The verdict may have been applied
//! by then, and the goal is not at that stop any more. So the rules refuse it the second time.

use std::cmp::Reverse;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;

use pefleet_kernel::event::Stop;
use pefleet_kernel::json::Map;
use pefleet_kernel::{Event, Kind, Origin, Refusal, decide};
use serde_json::{Deserializer, Value};

use crate::chain::{Chain, Halt, contain};
use crate::engine::{Engine, local_time, now};
use crate::facts;
use crate::store::{self, is_alive};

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

const TAKING: &str = ".taking.";

/// The name of a file while a process has it
fn claim(dir: &Path, pid: u32, name: &str) -> PathBuf {
    dir.join(format!("{TAKING}{pid}.{name}"))
}

/// Which process has this file, and its name before that. `None` if it is no claim.
fn claimed_by(file: &str) -> Option<(u32, &str)> {
    let (pid, name) = file.strip_prefix(TAKING)?.split_once('.')?;
    let pid = pid.parse().ok().filter(|pid| *pid > 0)?;
    (name.ends_with(".json") && !name.starts_with('.')).then_some((pid, name))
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
    let event = read(&claimed, name).map_err(Halt::Refused);
    let settled = event.and_then(|mut event| {
        let queue = engine.read()?;
        match &mut event {
            // A rejection needs it only for the comparison.
            Event::Reject { stop, .. } if !names_commit(stop.as_ref()) => {}
            Event::Approve { goal, commit, .. } | Event::Reject { goal, commit, .. } => {
                if let Some(goal) = queue.goal(goal) {
                    *commit = facts::hear_branch_tip(&engine.settings, goal).map_err(|why| {
                        engine.log(&format!("WARN the verdict {name} has to wait: {why}"));
                        let (kind, text) = (Kind::Wait, why);
                        Halt::Refused(Refusal { kind, text })
                    })?;
                }
            }
            _ => {}
        }
        Ok(engine.settle(&event, &mut |_| Ok(()))?)
    });
    match settled {
        Ok(settled) => {
            move_to(&claimed, dir, "applied", name);
            engine.follow(settled)?;
        }
        // An errand has started after we looked, or git does not answer.
        Err(Halt::Refused(refusal)) if refusal.kind == Kind::Wait && put_back() => {}
        Err(Halt::Refused(refusal)) => {
            // Was it the verdict, or is another goal damaged? Then it counts once that is repaired.
            let queue = engine.read().map_err(Halt::from);
            let usable = queue.and_then(|queue| Ok(queue.check_usable()?));
            if let Err(halt) = usable
                && put_back()
            {
                return Err(halt);
            }
            ignore(engine, &claimed, name, &refusal.text);
        }
        Err(halt) => {
            // Nothing was decided.
            put_back();
            return Err(halt);
        }
    }
    Ok(())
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

fn ignore(engine: &Engine, claimed: &Path, name: &str, why: &str) {
    let moved = move_to(claimed, &engine.settings.verdicts, "ignored", name);
    let _ = fs::write(format!("{}.reason", moved.display()), format!("{why}\n"));
    engine.log(&format!("VERDICT ignored: {name} ({why})"));
}

fn move_to(claimed: &Path, dir: &Path, place: &str, name: &str) -> PathBuf {
    let time = local_time(now()).replace(['-', ':'], "").replace(' ', "-");
    let place = dir.join(place);
    let _ = fs::create_dir_all(&place);
    let to = place.join(format!("{time}-{name}"));
    let _ = fs::rename(claimed, &to);
    to
}

/// What a file says, still without the commit, or why it counts for nothing
fn read(file: &Path, name: &str) -> Result<Event, Refusal> {
    let bytes = fs::read(file).unwrap_or_default();
    let documents = Deserializer::from_slice(store::without_mark(&bytes)).into_iter::<Value>();
    let documents: Vec<Value> = documents.collect::<Result<_, _>>().unwrap_or_default();
    let verdict = match documents.as_slice() {
        [Value::Object(verdict)] => understand(verdict, name),
        _ => Err("not a single JSON object"),
    };
    verdict.map_err(|why| Refusal {
        kind: Kind::No,
        text: why.into(),
    })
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
    let approves = match at("verdict").as_str() {
        Some("approve") => true,
        Some("reject") => false,
        _ => return Err("verdict is neither approve nor reject"),
    };
    let feedback = at("feedback")
        .as_str()
        .filter(|text| !text.trim().is_empty());
    if !approves && feedback.is_none() {
        return Err("reject without feedback");
    }
    let to = optional("to", "to is not a string")?;
    let source = optional("source", "source is not a string")?;
    let commit = optional("commit", "commit is not a string")?;
    if commit.as_deref().is_some_and(|commit| !is_full(commit)) {
        return Err("commit is not the full name of a commit, in lower case");
    }
    let by = Origin {
        source: source.unwrap_or_else(|| "unknown".into()),
        via: format!("verdict:{name}"),
    };
    let since = at("since").clone();
    let stop = Some(Stop {
        gate,
        since,
        commit,
    });
    Ok(match approves {
        true => Event::Approve {
            goal,
            seen: None,
            by,
            stop,
            commit: String::new(),
        },
        false => Event::Reject {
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

/// A commit as git and `gates` name it, with SHA-1 or SHA-256. A short name could never equal the tip of the branch.
fn is_full(commit: &str) -> bool {
    let digit = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
    matches!(commit.len(), 40 | 64) && commit.bytes().all(digit)
}
