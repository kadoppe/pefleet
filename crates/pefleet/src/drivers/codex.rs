//! What Codex CLI records about its sessions, read from its source (tag `rust-v0.177.3`), because it promises none of it.
//!
//! - Each session appends to a file of its own, `<sessions>/YYYY/MM/DD/rollout-<time>-<id>.jsonl`, in the directory of
//!   the day on which it began. Files older than seven days are compressed to `.zst`, and those are not read here.
//! - Each line is `{"timestamp", "type", "payload"}`. The first one is `session_meta`, with the `id` of the session, its
//!   working directory `cwd` and, for a subagent, `parent_thread_id`. Subagents have files of their own.
//! - Messages and calls are `response_item`s: a `message` with its `role`, a `function_call` or `custom_tool_call`
//!   with a `call_id`, and a `function_call_output` or `custom_tool_call_output` with the same one.
//! - `event_msg` has `task_complete` at the end of a turn, with an `error` if it failed, `turn_aborted`, and
//!   `token_count` with the state of the usage limits. `token_usage_record` has the tokens of each request to the model.
//! - Requests to the model and dialogs are not recorded.
//!
//! The last line may still be written, so a line that is not valid JSON is skipped everywhere. Whatever does not look like
//! this leads to what pefleet does without a transcript.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::Value;

use super::program::{End, Program};
use super::records::{all_lines, contains, last_lines, record, seconds, whole_lines};
use super::{
    Act, Arrival, Background, Build, Call, Conversation, Found, Harness, LaunchSpec, Login, Look,
    Mark, Obstacle, Permit, PersonalAgent, Probe, Request, Said, Tokens, Usage, last_words,
    not_found, version_in,
};

pub struct Codex {
    /// The kind for Herdr, and the command for Rex.
    pub kind: String,
    /// Arguments for every agent of this kind, separated by blanks.
    pub args: String,
    /// The directory `sessions` of Codex. `None` if the sessions must not be read.
    pub sessions: Option<PathBuf>,
    /// How many lines to read from the end of a session.
    pub tail: usize,
}

/// The name of the command
const COMMAND: &str = "codex";
/// How many directories of days are read, newest first. A worker that waits at a gate goes on writing into the file of
/// the day on which it began, and after seven days that one is compressed.
const DAYS: usize = 8;
/// What a subagent is started with
pub const SPAWN: &str = "spawn_agent";
/// How many characters of a text are enough to see what a call is for
const ENOUGH: usize = 200;

impl Codex {
    /// Does this kind of agent stand for Codex CLI? Herdr's kind and Rex's command name it.
    pub fn is_kind(kind: &str) -> bool {
        Path::new(kind)
            .file_name()
            .is_some_and(|name| name == COMMAND)
    }
}

// The latest session in this directory could be a worker or an unrelated conversation.
fn thread_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, byte)| match i {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

impl PersonalAgent for Codex {
    fn prepare(
        &self,
        _cwd: &Path,
        _name: &str,
        briefing: &str,
        words: &[&str],
    ) -> Result<Conversation, String> {
        let usage = "usage: pefleet orchestrate [resume UUID] [--model MODEL] [--] [QUESTION]";
        let mut args = Vec::new();
        let rest = match words {
            ["resume", id, rest @ ..] if thread_id(id) => {
                args.extend(["resume".to_owned(), (*id).to_owned()]);
                rest
            }
            ["resume", ..] => return Err(usage.into()),
            _ => words,
        };
        let rest = match rest {
            ["--model", model, rest @ ..] if !model.is_empty() && !model.starts_with('-') => {
                args.extend(["--model".to_owned(), (*model).to_owned()]);
                rest
            }
            _ => rest,
        };
        let question = match rest {
            [] => "Wait for the person's instructions before taking any action.",
            ["--", question] => question,
            [question] if *question != "resume" && !question.starts_with('-') => question,
            _ => return Err(usage.into()),
        };
        // One visible turn, also on resume. Leave the person's own instructions in place.
        args.push(format!("{briefing}\n{question}"));
        Ok(Conversation::Start {
            program: Program::new(COMMAND),
            args,
            warning: None,
        })
    }

    fn skills_update(&self) -> &'static str {
        "confirm the source first. For the Codex plugin `pefleet@pefleet` tracking the main branch of the official pefleet repository, run `codex plugin marketplace upgrade pefleet` and check the installed files. For manual links, run `git pull --ff-only` only in the confirmed dedicated checkout. Ask about other or mixed installs. Ask the person to restart Codex CLI"
    }
}

fn asker(id: &str) -> Option<String> {
    let fine = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let sound = (1..=64).contains(&id.len()) && id.chars().all(fine);
    sound.then(|| format!("{COMMAND}:{id}"))
}

impl Harness for Codex {
    fn look(&self, probe: &Probe) -> Look {
        let (kind, program) = (&self.kind, Program::new(&self.kind));
        let Some(path) = program.find() else {
            let repair = "install Codex CLI (https://developers.openai.com/codex/cli), so that `codex --version` works in this terminal. If it works only in a new one, its directory is missing in the PATH of this one";
            return Look::Obstacle(Obstacle {
                why: format!("the agent: {}", not_found(kind)),
                repair: repair.into(),
            });
        };
        let place = format!("{}, as pefleet finds it", path.display());
        match program.limited(&["--version"], probe) {
            (End::Exited(0), answer) => {
                let version = version_in(&answer).map(|version| format!(" {version}"));
                let version = version.unwrap_or_default();
                Look::Fine(format!("Codex CLI{version} ({place})"))
            }
            (End::Exited(_), answer) => Look::Unclear(format!(
                "`{kind} --version` fails: {} ({place})",
                last_words(&answer)
            )),
            _ => Look::Unclear(format!("`{kind} --version` does not answer ({place})")),
        }
    }

    /// `codex login status` exits with 0 if there is a login, and with 1 if there is none. It looks at the files of
    /// Codex, which are the same for every directory.
    fn login(&self, dir: &Path, _main: Option<&Path>, _own_args: &str, probe: &Probe) -> Login {
        let said = Program::new(&self.kind).outputs_in(dir, &["login", "status"], probe);
        match said.end {
            End::Exited(0) => Login::Done,
            End::Exited(1) => Login::Missing(Obstacle {
                why: "Codex CLI has no login".into(),
                repair: format!("run `{} login`", self.kind),
            }),
            End::TimedOut => Login::NoAnswer,
            _ => Login::Unknown,
        }
    }

    /// Its sandbox lets no commit through in a worktree, and neither the notes, the cards nor the network.
    fn to_look_at(&self, dir: &Path, login: &Login) -> String {
        let (kind, dir) = (&self.kind, dir.display());
        let what = match login {
            Login::Unknown | Login::NoAnswer => "login, trust and approvals",
            Login::Done | Login::Missing(_) => "trust and approvals",
        };
        format!(
            "{what} of the agent: run `{kind}` once in {dir}. If it asks whether you trust the folder, answer it, and see whether it shows anything else. In its sandbox, a worker of Codex cannot commit, write its notes or cards, or reach the network without approval, so give it `--approve-for-me` in PEFLEET_AGENT_ARGS or --agent-args, or rules of your own. See \"What pefleet allows a worker\" in docs/OPERATING.md"
        )
    }

    /// Codex sets it for every command that it runs.
    fn session_variable(&self) -> Option<&'static str> {
        Some("CODEX_THREAD_ID")
    }

    fn asker(&self, variable: &dyn Fn(&str) -> Option<String>) -> Option<String> {
        asker(&variable(self.session_variable()?)?)
    }

    fn asker_of(&self, session: &Path) -> Option<String> {
        asker(meta(session)?["id"].as_str()?)
    }

    /// Codex takes no permission on its command line: its rules are in files, and they match no command with a
    /// variable in front of it or a heredoc, which the card has. So nothing that is `allowed` is passed on.
    fn launch(&self, own_args: Option<&str>, _allowed: &[Permit]) -> LaunchSpec {
        let own = own_args.unwrap_or_default().split_whitespace();
        let words = self.args.split_whitespace().chain(own);
        LaunchSpec {
            kind: self.kind.clone(),
            args: words.map(String::from).collect(),
            settings: None,
            reports: false,
        }
    }

    fn build(&self) -> Option<Build> {
        Build::of(&Program::new(&self.kind))
    }

    fn is_in_flux(&self, before: Option<&Build>, probe: &Probe) -> bool {
        let now = self.build();
        if now.as_ref() != before {
            return true;
        }
        now.is_some() && Program::new(&self.kind).finish(&["--version"], probe) != End::Exited(0)
    }

    /// Other sessions may have been started in the same directory, so only one that contains the token counts.
    fn session(&self, dir: &Path, token: &str, known: Option<&Path>) -> Option<PathBuf> {
        let sessions = self.sessions.as_ref()?;
        if token.is_empty() {
            return None;
        }
        if let Some(known) = known.filter(|known| known.is_file()) {
            return Some(known.into());
        }
        let needle = format!("`{token}`");
        let files = rollouts(sessions, None).into_iter();
        let mut files = files.filter(|file| is_of(file, dir));
        // The newest first
        files.find(|file| contains(file, &needle))
    }

    /// Codex writes the file of a session only once the first message is submitted, and each message as it is
    /// submitted. So no message since then means that nothing was submitted. But only if this is where the agent writes:
    /// without the home of Codex, which it has from its first start, the agent writes somewhere else, as from a sandbox
    /// of pefleet.
    fn arrival(&self, dir: &Path, mark: Option<&str>, since: i64) -> Option<Arrival> {
        let sessions = self.sessions.as_ref()?;
        if !sessions.parent().is_some_and(Path::is_dir) {
            return None;
        }
        let mut other = false;
        for file in rollouts(sessions, None) {
            if !is_newer(&file, since) || !is_of(&file, dir) {
                continue;
            }
            for line in all_lines(&file) {
                let Some(record) = record(&line) else {
                    continue;
                };
                let payload = &record["payload"];
                let is_message = record["type"] == "response_item"
                    && payload["type"] == "message"
                    && payload["role"] == "user";
                if !is_message || time_of(&record).is_none_or(|at| at < since) {
                    continue;
                }
                match mark {
                    Some(mark) if !payload["content"].to_string().contains(mark) => other = true,
                    _ => return Some(Arrival::Arrived),
                }
            }
        }
        Some(match other {
            true => Arrival::Other,
            false => Arrival::Nothing,
        })
    }

    /// Subagents write to files of their own, so those count as well.
    fn last_record(&self, session: &Path) -> Option<i64> {
        let mut lines = last_lines(session, self.tail).unwrap_or_default();
        for file in self.subagents_of(session) {
            lines.extend(last_lines(&file, 20).unwrap_or_default());
        }
        let times = lines.iter().filter_map(|line| time_of(&record(line)?));
        times.max()
    }

    fn open_calls(&self, session: &Path) -> Vec<String> {
        let lines = last_lines(session, self.tail).unwrap_or_default();
        let items: Vec<Value> = lines.iter().filter_map(|line| item(line)).collect();
        let finished: BTreeSet<&str> = items
            .iter()
            .filter(|item| is_result(item))
            .filter_map(|item| item["call_id"].as_str())
            .collect();
        let open = items.iter().filter(|item| is_call(item));
        let open = open.filter(|call| {
            !call["call_id"]
                .as_str()
                .is_some_and(|id| finished.contains(id))
        });
        let names: BTreeSet<&str> = open.map(tool_of).collect();
        names.into_iter().map(String::from).collect()
    }

    fn activity(&self, session: &Path, mut mark: Mark, texts: bool) -> (Vec<Act>, Mark) {
        if self.sessions.is_none() {
            return (Vec::new(), mark);
        }
        let mut acts = Vec::new();
        for file in [session.to_path_buf()]
            .into_iter()
            .chain(self.subagents_of(session))
        {
            let from = mark.0.get(&file).copied().unwrap_or(0);
            let Ok((bytes, end)) = whole_lines(&file, from) else {
                continue;
            };
            let lines = bytes.split(|byte| *byte == b'\n');
            acts.extend(lines.filter_map(|line| act(&record(line)?, texts)));
            mark.0.insert(file, end);
        }
        acts.sort_by_key(|act| act.at);
        (acts, mark)
    }

    /// Codex does not record its requests to the model.
    fn awaits_model(&self, _session: &Path) -> bool {
        false
    }

    /// A limit ends a turn with an error that says so. Another message of the person ends it.
    fn said(&self, session: &Path) -> Option<Said> {
        let lines = last_lines(session, self.tail).unwrap_or_default();
        let records: Vec<Value> = lines.iter().filter_map(|line| record(line)).collect();
        let mut asked_again = false;
        for record in records.iter().rev() {
            let payload = &record["payload"];
            match (record["type"].as_str(), payload["type"].as_str()) {
                (Some("response_item"), Some("message")) if payload["role"] == "user" => {
                    asked_again = true;
                }
                (Some("event_msg"), Some("task_complete" | "turn_aborted"))
                    if is_limit(&payload["error"]) =>
                {
                    if asked_again {
                        return None;
                    }
                    return Some(Said::Limit {
                        at: time_of(record)?,
                        until: resets_at(&records),
                    });
                }
                (Some("response_item"), Some("message")) if payload["role"] == "assistant" => {
                    return Some(Said::Answer {
                        at: time_of(record)?,
                    });
                }
                _ => {}
            }
        }
        None
    }

    /// Commands in the background of Codex leave no sign of their end in the record.
    fn background(&self, _session: &Path) -> Background {
        Background::default()
    }

    fn usage(&self, requests: &[Request]) -> Vec<Found> {
        match &self.sessions {
            Some(sessions) => usage(sessions, requests),
            None => vec![Found::Unknown; requests.len()],
        }
    }
}

impl Codex {
    /// The files of the subagents of a session: they name it as their parent, and begin on its day or later.
    fn subagents_of(&self, session: &Path) -> Vec<PathBuf> {
        let Some(sessions) = &self.sessions else {
            return Vec::new();
        };
        let Some(id) = meta(session).and_then(|meta| meta["id"].as_str().map(String::from)) else {
            return Vec::new();
        };
        let day = session.parent().map(Path::to_path_buf);
        let files = rollouts(sessions, day.as_deref()).into_iter();
        let files = files.filter(|file| file != session);
        files
            .filter(|file| meta(file).is_some_and(|meta| meta["parent_thread_id"] == *id))
            .collect()
    }
}

/// The plain files of sessions in the newest directories of days, newest first. With `since`, only those of that day and
/// later ones.
fn rollouts(sessions: &Path, since: Option<&Path>) -> Vec<PathBuf> {
    let below = |dir: &Path| -> Vec<PathBuf> {
        let entries = fs::read_dir(dir).into_iter().flatten().flatten();
        let mut dirs: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
        dirs.retain(|path| path.is_dir() && is_number(path));
        dirs.sort();
        dirs.reverse();
        dirs
    };
    let years = below(sessions);
    let months = years.iter().flat_map(|year| below(year));
    let days = months.flat_map(|month| below(&month));
    let days = days.filter(|day| since.is_none_or(|since| day.as_path() >= since));
    let mut files = Vec::new();
    for day in days.take(DAYS) {
        let entries = fs::read_dir(&day).into_iter().flatten().flatten();
        let mut here: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
        here.retain(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with("rollout-") && name.ends_with(".jsonl") && path.is_file()
        });
        // The name begins with the time.
        here.sort();
        here.reverse();
        files.extend(here);
    }
    files
}

/// Was the file changed at that time or later, in seconds since 1970? A file whose time cannot be read counts.
fn is_newer(file: &Path, since: i64) -> bool {
    let changed = fs::metadata(file).and_then(|data| data.modified());
    let seconds = changed
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok());
    seconds.is_none_or(|seconds| i64::try_from(seconds.as_secs()).unwrap_or(i64::MAX) >= since - 1)
}

fn is_number(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit())
}

/// What the first line says about the session
fn meta(file: &Path) -> Option<Value> {
    let first = all_lines(file).next()?;
    let line = record(&first)?;
    (line["type"] == "session_meta").then(|| line["payload"].clone())
}

/// Was the session started in this directory, and not by another one? Codex may have resolved its links. A subagent that
/// was forked has a copy of the messages of its parent, with the token, so its file would pass for that of the worker.
fn is_of(file: &Path, dir: &Path) -> bool {
    let Some(meta) = meta(file) else {
        return false;
    };
    if !meta["parent_thread_id"].is_null() {
        return false;
    }
    let Some(cwd) = meta["cwd"].as_str().map(Path::new) else {
        return false;
    };
    cwd == dir || dir.canonicalize().is_ok_and(|resolved| resolved == cwd)
}

fn time_of(record: &Value) -> Option<i64> {
    seconds(record["timestamp"].as_str()?)
}

/// The payload of a line that is a `response_item`
fn item(line: &[u8]) -> Option<Value> {
    let record = record(line)?;
    (record["type"] == "response_item").then(|| record["payload"].clone())
}

const CALLS: [&str; 3] = ["function_call", "custom_tool_call", "local_shell_call"];
const RESULTS: [&str; 2] = ["function_call_output", "custom_tool_call_output"];

fn is_call(item: &Value) -> bool {
    CALLS.iter().any(|kind| item["type"] == *kind)
}

fn is_result(item: &Value) -> bool {
    RESULTS.iter().any(|kind| item["type"] == *kind)
}

fn tool_of(call: &Value) -> &str {
    match call["type"].as_str() {
        Some("local_shell_call") => "shell",
        _ => call["name"].as_str().unwrap_or("?"),
    }
}

/// Does this error say that a usage limit is reached? Codex writes the kind of error as a word, or as an object with
/// that word as its only key.
fn is_limit(error: &Value) -> bool {
    let info = &error["codex_error_info"];
    info == "usage_limit_exceeded" || info.get("usage_limit_exceeded").is_some()
}

/// When the latest window of a limit that is used up ends
fn resets_at(records: &[Value]) -> Option<i64> {
    let counts = records.iter().rev().filter(|record| {
        record["type"] == "event_msg" && record["payload"]["type"] == "token_count"
    });
    let mut limits = counts.map(|record| &record["payload"]["rate_limits"]);
    let latest = limits.find(|limits| limits.is_object())?;
    let windows = ["primary", "secondary"].map(|name| &latest[name]);
    let full = windows.into_iter().filter(|window| {
        window["used_percent"]
            .as_f64()
            .is_some_and(|used| used >= 100.0)
    });
    full.filter_map(|window| window["resets_at"].as_i64()).max()
}

/// Nothing for the lines with which Codex keeps its books
fn act(record: &Value, texts: bool) -> Option<Act> {
    if record["type"] != "response_item" {
        return None;
    }
    let item = &record["payload"];
    let id = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let (calls, results) = if is_call(item) {
        let call = Call {
            id: id(&item["call_id"]),
            tool: tool_of(item).to_lowercase(),
            text: texts.then(|| purpose(item)).flatten(),
        };
        (vec![call], Vec::new())
    } else if is_result(item) {
        (Vec::new(), vec![id(&item["call_id"])])
    } else if item["type"] == "message" {
        (Vec::new(), Vec::new())
    } else {
        return None;
    };
    Some(Act {
        at: time_of(record)?,
        calls,
        results,
    })
}

/// Only what is known to say what a call is for: the command, or the first file of a patch.
fn purpose(call: &Value) -> Option<String> {
    let arguments: Value = call["arguments"]
        .as_str()
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_default();
    let command = match &arguments["command"] {
        Value::Array(words) => Some(
            words
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" "),
        ),
        other => other.as_str().map(String::from),
    };
    let patched = call["input"].as_str().and_then(|patch| {
        let files = patch.lines().filter_map(|line| {
            let line = line.strip_prefix("*** ")?;
            ["Update File: ", "Add File: ", "Delete File: "]
                .iter()
                .find_map(|kind| line.strip_prefix(kind))
        });
        files.map(String::from).next()
    });
    let texts = [
        arguments["cmd"].as_str().map(String::from),
        command,
        patched,
    ];
    let texts = texts.into_iter().flatten();
    let mut texts = texts.map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "));
    let text = texts.find(|text| !text.is_empty())?;
    Some(text.chars().take(ENOUGH).collect())
}

/// The tokens of each request, from the `token_usage_record`s of its session and its subagents. A request begins with
/// the message that has its token, and ends where the next one begins.
fn usage(sessions: &Path, requests: &[Request]) -> Vec<Found> {
    let codex = Codex {
        kind: COMMAND.into(),
        args: String::new(),
        sessions: Some(sessions.into()),
        tail: 0,
    };
    let mut found: Vec<Option<Usage>> = vec![None; requests.len()];
    let files = rollouts(sessions, None);
    let mut seen_any = false;
    let mut counted = BTreeSet::new();
    for file in &files {
        let here: Vec<(usize, String)> = requests
            .iter()
            .enumerate()
            .filter(|(_, request)| !request.token.is_empty() && is_of(file, request.dir))
            .map(|(i, request)| (i, format!("`{}`", request.token)))
            .collect();
        if here.is_empty() || !counted.insert(file.clone()) {
            continue;
        }
        // When each request began, by its index
        let mut begins: BTreeMap<i64, usize> = BTreeMap::new();
        let mut current = None;
        for line in all_lines(file) {
            let Some(record) = record(&line) else {
                continue;
            };
            let payload = &record["payload"];
            if record["type"] == "response_item"
                && payload["type"] == "message"
                && payload["role"] == "user"
            {
                let text = payload["content"].to_string();
                if let Some((i, _)) = here.iter().find(|(_, mark)| text.contains(mark.as_str())) {
                    current = Some(*i);
                    found[*i].get_or_insert_with(Usage::new);
                    seen_any = true;
                    if let Some(at) = time_of(&record) {
                        begins.entry(at).or_insert(*i);
                    }
                }
            }
            if let (Some(i), Some((model, tokens))) = (current, tokens_of(&record)) {
                add(found[i].get_or_insert_with(Usage::new), model, tokens);
            }
        }
        for subagent in codex.subagents_of(file) {
            for line in all_lines(&subagent) {
                let Some(record) = record(&line) else {
                    continue;
                };
                let Some((model, tokens)) = tokens_of(&record) else {
                    continue;
                };
                let at = time_of(&record).unwrap_or_default();
                if let Some((_, i)) = begins.range(..=at).next_back() {
                    add(found[*i].get_or_insert_with(Usage::new), model, tokens);
                }
            }
        }
    }
    let found = found.into_iter();
    found
        .map(|used| match used {
            Some(used) => Found::Used(used),
            None if seen_any => Found::NotThere,
            None => Found::Unknown,
        })
        .collect()
}

fn add(usage: &mut Usage, model: String, tokens: Tokens) {
    let sum = usage.entry(model).or_default();
    sum.input += tokens.input;
    sum.cache_write += tokens.cache_write;
    sum.cache_read += tokens.cache_read;
    sum.output += tokens.output;
}

/// The tokens of one request to the model. Codex counts what came from the cache as input too.
fn tokens_of(record: &Value) -> Option<(String, Tokens)> {
    if record["type"] != "token_usage_record" {
        return None;
    }
    let payload = &record["payload"];
    let usage = &payload["usage"];
    let number = |key: &str| usage[key].as_u64().unwrap_or_default();
    let cache_read = number("cached_input_tokens");
    let tokens = Tokens {
        input: number("input_tokens").saturating_sub(cache_read),
        cache_write: number("cache_write_input_tokens"),
        cache_read,
        output: number("output_tokens"),
    };
    let model = payload["model"].as_str().unwrap_or("unknown").to_string();
    Some((model, tokens))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_is_a_word_or_an_object() {
        let word = serde_json::json!({"codex_error_info": "usage_limit_exceeded"});
        let object = serde_json::json!({"codex_error_info": {"usage_limit_exceeded": null}});
        let other = serde_json::json!({"codex_error_info": "context_window_exceeded"});
        assert!(is_limit(&word));
        assert!(is_limit(&object));
        assert!(!is_limit(&other));
        assert!(!is_limit(&Value::Null));
    }

    #[test]
    fn a_call_says_what_it_is_for() {
        let exec = serde_json::json!({"type": "function_call", "name": "exec_command", "call_id": "c1",
            "arguments": "{\"cmd\":\"cargo   test\"}"});
        let patch = serde_json::json!({"type": "custom_tool_call", "name": "apply_patch", "call_id": "c2",
            "input": "*** Begin Patch\n*** Update File: src/a.rs\n@@\n"});
        assert_eq!(purpose(&exec).as_deref(), Some("cargo test"));
        assert_eq!(purpose(&patch).as_deref(), Some("src/a.rs"));
    }
}
