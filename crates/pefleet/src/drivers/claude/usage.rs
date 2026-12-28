//! What the sessions of Claude Code say about tokens.
//!
//! - Each answer of the model has one record for each of its blocks, all with the same `message.id` and the same
//!   `message.usage`. So an answer counts once, with the time of its first record.
//! - Behind one answer can be several calls, also to other models. `usage.iterations` lists them all, and what
//!   `usage` itself has is only a part of that.
//! - Subagents write to files of their own in `<session id>/subagents`, and the result of the call that started one
//!   has its ID.
//! - After a compaction, old requests can be in the file again, behind newer ones. So a request begins at the
//!   earliest time of its token, and an answer belongs to the request that began last before it.
//!
//! None of this is promised. Whatever does not look like it makes the whole session unknown: a number that leaves
//! something out would look right.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::path::Path;

use serde_json::Value;

use super::{record, seconds, sessions_in, sessions_of};
use crate::drivers::{Found, Request, Tokens, Usage};

pub fn usage(projects: &Path, requests: &[Request]) -> Vec<Found> {
    let mut dirs: Vec<&Path> = requests.iter().map(|request| request.dir).collect();
    dirs.sort();
    dirs.dedup();

    let mut found: Vec<Option<Found>> = vec![None; requests.len()];
    // Directories with sessions that could all be read
    let mut readable = HashSet::new();
    let mut sessions = Vec::new();
    for dir in dirs {
        let here = requests.iter().enumerate();
        let here = here.filter(|(_, request)| request.dir == dir && !request.token.is_empty());
        let marks: Vec<(usize, String)> = here
            .map(|(i, request)| (i, format!("`{}`", request.token)))
            .collect();
        let files = sessions_of(projects, dir);
        let mut all_read = !files.is_empty();
        for file in files {
            let session = Session::read(&file, &marks);
            all_read &= session.main.sound;
            if !session.main.requests.is_empty() {
                sessions.push(session);
            }
        }
        if all_read {
            readable.insert(dir);
        }
    }
    // A session that was continued under another name begins with a copy of the earlier one, but the files of the
    // subagents stay where they were.
    let mut counted = HashSet::new();
    let names = sessions.iter().flat_map(|session| session.names.iter());
    let present: HashSet<String> = names.cloned().collect();
    for session in sessions {
        for (i, used) in session.divided(&present, &mut counted) {
            let sum = found[i].take().unwrap_or_else(|| Found::Used(Usage::new()));
            found[i] = Some(match (sum, used) {
                (Found::Used(sum), Some(used)) => Found::Used(added(sum, used)),
                _ => Found::Unknown,
            });
        }
    }
    // If there is no trace of any request, the sessions may be gone, or look different by now.
    let traces = found.iter().any(Option::is_some);
    let missing = |request: &Request| match traces && readable.contains(request.dir) {
        true => Found::NotThere,
        false => Found::Unknown,
    };
    let found = found.into_iter().zip(requests);
    found
        .map(|(found, request)| found.unwrap_or_else(|| missing(request)))
        .collect()
}

/// An answer of the model, with the calls behind it
struct Answer {
    /// Of its first record, in seconds since 1970
    time: i64,
    used: Usage,
    /// The output as the record says it, to tell which of its records is the latest
    output: u64,
}

/// What a file says
struct Content {
    /// When each request began, by its position
    requests: HashMap<usize, i64>,
    /// By ID
    answers: HashMap<String, Answer>,
    /// The IDs of the subagents that were started
    started: HashSet<String>,
    /// Was everything understood?
    sound: bool,
}

struct Session {
    main: Content,
    subagents: Vec<Content>,
    /// The names of their files
    names: Vec<String>,
}

impl Session {
    /// `marks` are what the requests have in them, with their positions. If the session has none of them, nobody
    /// needs its subagents.
    fn read(file: &Path, marks: &[(usize, String)]) -> Session {
        let main = Content::read(file, marks);
        let (mut subagents, mut names) = (Vec::new(), Vec::new());
        if !main.requests.is_empty() {
            let below = file.with_extension("").join("subagents");
            if read_below(&below, &mut subagents, &mut names).is_err() {
                subagents.push(Content::unknown());
            }
        }
        Session {
            main,
            subagents,
            names,
        }
    }

    /// What each of its requests has used, and nothing if that is unknown. `present` are the files of all subagents.
    fn divided(
        self,
        present: &HashSet<String>,
        counted: &mut HashSet<String>,
    ) -> Vec<(usize, Option<Usage>)> {
        let mut starts: Vec<(i64, usize)> =
            self.main.requests.iter().map(|(i, t)| (*t, *i)).collect();
        starts.sort_unstable();
        let mut started = self.main.started.iter();
        let all_there = started.all(|id| present.contains(&format!("agent-{id}")));
        let sound = all_there && self.main.sound && self.subagents.iter().all(|file| file.sound);
        // Without any answer, the records may have got another form.
        if !sound || self.main.answers.is_empty() {
            return starts.into_iter().map(|(_, i)| (i, None)).collect();
        }
        let mut used: Vec<Usage> = vec![Usage::new(); starts.len()];
        for file in std::iter::once(self.main).chain(self.subagents) {
            for (id, answer) in file.answers {
                let after = starts.partition_point(|(start, _)| *start <= answer.time);
                // What comes before the first request is not about the goal.
                if after > 0 && counted.insert(id) {
                    used[after - 1] = added(std::mem::take(&mut used[after - 1]), answer.used);
                }
            }
        }
        let used = used.into_iter().map(Some);
        starts.into_iter().map(|(_, i)| i).zip(used).collect()
    }
}

/// Read the files of all subagents. Those of a workflow are one directory deeper.
fn read_below(dir: &Path, found: &mut Vec<Content>, names: &mut Vec<String>) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    for file in sessions_in(dir) {
        found.push(Content::read(&file, &[]));
        let name = file.file_stem().unwrap_or_default();
        names.push(name.to_string_lossy().into_owned());
    }
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            read_below(&entry.path(), found, names)?;
        }
    }
    Ok(())
}

impl Content {
    fn unknown() -> Content {
        Content {
            requests: HashMap::new(),
            answers: HashMap::new(),
            started: HashSet::new(),
            sound: false,
        }
    }

    fn read(file: &Path, marks: &[(usize, String)]) -> Content {
        let mut content = Content {
            sound: true,
            ..Content::unknown()
        };
        let Ok(file) = File::open(file) else {
            return Content::unknown();
        };
        let mut cut_off = false;
        for line in BufReader::new(file).split(b'\n') {
            // Only the last line may still be written.
            let Some(line) = line.ok().filter(|_| !cut_off) else {
                content.sound = false;
                return content;
            };
            let text = String::from_utf8_lossy(&line);
            let has_mark = marks.iter().any(|(_, mark)| text.contains(mark.as_str()));
            // Most of a file is in other records. Parsing them would take most of the time.
            let words = ["\"assistant\"", "\"agentId\""];
            if !has_mark && !words.iter().any(|word| text.contains(word)) {
                continue;
            }
            let Some(record) = record(&line) else {
                cut_off = true;
                continue;
            };
            if record["type"] == "assistant" {
                content.sound &= content.take_answer(&record).is_some();
                continue;
            }
            let agent = record["toolUseResult"]["agentId"].as_str();
            content.started.extend(agent.map(String::from));
            if has_mark {
                content.sound &= content.take_requests(&record, marks).is_some();
            }
        }
        content
    }

    /// The same for both: `None` if the record is not what this expects.
    fn take_answer(&mut self, record: &Value) -> Option<()> {
        let message = &record["message"];
        let id = message["id"].as_str()?;
        let time = time_of(record)?;
        let (used, output) = used_by(message)?;
        let answer = self.answers.entry(id.into()).or_insert(Answer {
            time,
            used: Usage::new(),
            output: 0,
        });
        answer.time = answer.time.min(time);
        if output >= answer.output {
            (answer.used, answer.output) = (used, output);
        }
        Some(())
    }

    fn take_requests(&mut self, record: &Value, marks: &[(usize, String)]) -> Option<()> {
        let text = typed(record);
        for (i, mark) in marks {
            if text.contains(mark.as_str()) {
                let time = time_of(record)?;
                let start = self.requests.entry(*i).or_insert(time);
                *start = time.min(*start);
            }
        }
        Some(())
    }
}

fn time_of(record: &Value) -> Option<i64> {
    seconds(record["timestamp"].as_str()?)
}

/// The text that somebody has typed. While the agent works, that is an attachment. What a tool has printed does
/// not count, because an agent may look at the requests of others.
pub(super) fn typed(record: &Value) -> String {
    let attachment = &record["attachment"];
    if record["type"] == "attachment" && attachment["type"] == "queued_command" {
        return attachment["prompt"].as_str().unwrap_or_default().into();
    }
    if record["type"] != "user" {
        return String::new();
    }
    let content = &record["message"]["content"];
    if let Some(text) = content.as_str() {
        return text.into();
    }
    let parts = content.as_array().into_iter().flatten();
    let texts = parts.filter(|part| part["type"] == "text");
    let texts: Vec<&str> = texts.filter_map(|part| part["text"].as_str()).collect();
    texts.join("\n")
}

/// The tokens of all calls behind an answer, and the output that the answer itself has
fn used_by(message: &Value) -> Option<(Usage, u64)> {
    let usage = &message["usage"];
    let whole = tokens(usage)?;
    let calls = match &usage["iterations"] {
        Value::Null => &[],
        Value::Array(calls) => calls.as_slice(),
        _ => return None,
    };
    let own = &message["model"];
    let mut used = Usage::new();
    let mut add = |model: &Value, tokens: Tokens| {
        used = added(
            std::mem::take(&mut used),
            [(model.as_str()?.into(), tokens)].into(),
        );
        Some(())
    };
    if calls.is_empty() {
        add(own, whole)?;
    }
    for call in calls {
        let model = &call["model"];
        add(if model.is_null() { own } else { model }, tokens(call)?)?;
    }
    Some((used, whole.output))
}

fn tokens(usage: &Value) -> Option<Tokens> {
    Some(Tokens {
        input: usage["input_tokens"].as_u64()?,
        cache_write: usage["cache_creation_input_tokens"].as_u64()?,
        cache_read: usage["cache_read_input_tokens"].as_u64()?,
        output: usage["output_tokens"].as_u64()?,
    })
}

/// Both together, without models that have used nothing. Claude Code writes messages of its own like answers of
/// such a model.
fn added(mut sum: Usage, more: Usage) -> Usage {
    for (model, more) in more {
        if more != Tokens::default() {
            let tokens = sum.entry(model).or_default();
            tokens.input = tokens.input.saturating_add(more.input);
            tokens.cache_write = tokens.cache_write.saturating_add(more.cache_write);
            tokens.cache_read = tokens.cache_read.saturating_add(more.cache_read);
            tokens.output = tokens.output.saturating_add(more.output);
        }
    }
    sum
}
