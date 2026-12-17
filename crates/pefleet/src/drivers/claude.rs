//! What Claude Code records about its sessions.
//!
//! It appends to one file per session: `<projects>/<working directory with everything but letters and
//! digits replaced by ->/<session id>.jsonl`. Each line is a record, and messages and tool results
//! carry a timestamp. The modification time of the file says nothing about the last activity, because
//! bookkeeping records without a timestamp change it too.
//!
//! The scripts of the skill `give-feedback` in `claude-plugin/` know this format too, for what a person has typed.
//!
//! The last line may still be written, so a line that is not valid JSON is skipped everywhere.

mod activity;
mod conversation;
mod login;
mod usage;

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use super::program::{End, Program};
use super::reports;
use super::{
    Act, Background, Build, Conversation, Found, Harness, LaunchSpec, Login, Look, Mark, Permit,
    Probe, Request, Running, Said, last_words, not_found, version_in,
};

pub struct ClaudeCode {
    /// How to call it for a person. Workers are started with `kind`.
    pub program: Program,
    /// The time limit for the list of sessions. A person waits for it.
    pub list_limit: Duration,
    /// A directory for short-lived files
    pub scratch: PathBuf,
    /// The kind for Herdr, and the command for Rex.
    pub kind: String,
    /// Arguments for every agent, separated by blanks.
    pub args: String,
    /// The directory of all sessions. `None` if they must not be read.
    pub projects: Option<PathBuf>,
    /// How many lines to read from the end of a session.
    pub tail: usize,
}

/// The name of the command
const COMMAND: &str = "claude";

impl ClaudeCode {
    /// The kind can stand for another agent, about which nothing is known here.
    fn is_claude(&self) -> bool {
        Path::new(&self.kind)
            .file_name()
            .is_some_and(|name| name == COMMAND)
    }
}

/// The rule for `--allowedTools`. `None` if the path would make it one for something else.
fn rule(permit: &Permit) -> Option<String> {
    match permit {
        Permit::Command(command) => Some(format!("Bash({command}:*)")),
        // `Edit` covers every tool that writes files, reading this one, and `>>` in the shell. Of an absolute path, the rule
        // wants two slashes (tried with 2.1.348).
        Permit::File(path) => {
            let path = path.to_str().filter(|path| is_literal(path))?;
            Some(format!("Edit(/{path})"))
        }
    }
}

/// Does a rule with this path mean this one file? The path in it is a pattern, as in `.gitignore`. And the list of rules
/// is divided at blanks and commas outside of parentheses, where the first `)` seems to end all of them: with 2.1.348, a
/// file below `a (b)` was allowed, and one below `a (b) c` was not.
fn is_literal(path: &str) -> bool {
    let after = path.split_once(')').map_or("", |(_, after)| after);
    !path.contains(['*', '?', '[', ']', '{', '}', '!', '\\'])
        && !path.contains(char::is_control)
        && !after.contains([' ', ','])
}

/// Claude Code proposes the next request in its empty input line. A person can take that for the text of somebody, and so
/// can Orca. The documentation says that this variable goes before the setting `promptSuggestionEnabled`, and that `env`
/// in these settings goes before the variables of the shell and the settings of the person.
fn no_suggestions() -> Value {
    json!({"env": {"CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION": "false"}})
}

fn asker(id: &str) -> Option<String> {
    let fine = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let sound = (1..=64).contains(&id.len()) && id.chars().all(fine);
    sound.then(|| format!("{COMMAND}:{id}"))
}

impl Harness for ClaudeCode {
    /// Another agent is never run, because nobody knows what it would do. And for Herdr, its kind need not be
    /// the name of a program.
    fn look(&self, probe: &Probe) -> Look {
        let (kind, program) = (&self.kind, Program::new(&self.kind));
        let found = program.find();
        if !self.is_claude() {
            let place = match found {
                Some(path) => format!("it is at {}", path.display()),
                None => not_found(kind),
            };
            return Look::Unclear(format!(
                "the agent {kind}: pefleet knows only Claude Code ({place}). See whether your terminal can start it"
            ));
        }
        let Some(path) = found else {
            let repair = "install Claude Code (https://claude.com/claude-code), so that `claude --version` works in this terminal. If it works only in a new one, its directory is missing in the PATH of this one";
            return Look::obstacle(format!("the agent: {}", not_found(kind)), repair);
        };
        // The terminal has a PATH of its own, and may start another one.
        let place = format!("{}, as pefleet finds it", path.display());
        match program.limited(&["--version"], probe) {
            (End::Exited(0), answer) => {
                let version = version_in(&answer).map(|version| format!(" {version}"));
                Look::Fine(format!(
                    "Claude Code{} ({place})",
                    version.unwrap_or_default()
                ))
            }
            (End::Exited(_), answer) => Look::Unclear(format!(
                "`{kind} --version` fails: {} ({place})",
                last_words(&answer)
            )),
            _ => Look::Unclear(format!("`{kind} --version` does not answer ({place})")),
        }
    }

    fn login(&self, dir: &Path, main: Option<&Path>, own_args: &str, probe: &Probe) -> Login {
        if !self.is_claude() {
            return Login::Unknown;
        }
        let args = self.launch(Some(own_args), &[]).args;
        login::login(&Program::new(&self.kind), &args, dir, main, probe)
    }

    /// The trust and the permissions are not read from the files of the agent. They come from several places, so a
    /// part of them proves nothing.
    fn to_look_at(&self, dir: &Path, login: &Login) -> String {
        let (kind, dir) = (&self.kind, dir.display());
        if !self.is_claude() {
            return format!(
                "login, trust and permissions of the agent: start {kind} once by hand in {dir}, and see whether it asks anything"
            );
        }
        let what = match login {
            Login::Unknown | Login::NoAnswer => "login, trust and permissions",
            Login::Done | Login::Missing(_) => "trust and permissions",
        };
        format!(
            "{what} of the agent: run `{kind}` once in {dir}. If it asks whether you trust the folder, answer it. Under /permissions, see whether it may edit files and run `git add` and `git commit` without asking. A goal is parked when its agent asks and nobody answers in time. Worktrees have only committed files, so commit .claude/settings.json if your permissions are there"
        )
    }

    /// Claude Code sets it for every command that it runs, also for one in the background, and promises that in its
    /// documentation. Its subagents have the same one. `/clear` begins another one.
    fn session_variable(&self) -> Option<&'static str> {
        Some("CLAUDE_CODE_SESSION_ID")
    }

    /// This has nothing to do with `kind`, which is about the workers.
    fn asker(&self, variable: &dyn Fn(&str) -> Option<String>) -> Option<String> {
        asker(&variable(self.session_variable()?)?)
    }

    /// The record has the name of the session.
    fn asker_of(&self, session: &Path) -> Option<String> {
        asker(session.file_stem()?.to_str()?)
    }

    /// `--allowedTools` adds to the settings of the person and to the same option in their arguments, and what they deny
    /// stays denied (tried with 2.1.347). It is one word with a `=`, because without that it would take the words after it.
    ///
    /// Nobody promises what a second `--settings` does to the first, so there are none if the person has their own.
    fn launch(&self, own_args: Option<&str>, allowed: &[Permit]) -> LaunchSpec {
        let own = own_args.unwrap_or_default().split_whitespace();
        let words = self.args.split_whitespace().chain(own);
        let words: Vec<String> = words.map(String::from).collect();
        let settings = self.is_claude() && !reports::has_settings(&words);
        let allowed = allowed.iter().filter(|_| self.is_claude());
        let allowed = allowed.filter_map(rule);
        let allowed = allowed.map(|rule| format!("--allowedTools={rule}"));
        LaunchSpec {
            kind: self.kind.clone(),
            args: words.into_iter().chain(allowed).collect(),
            settings: settings.then(no_suggestions),
        }
    }

    fn build(&self) -> Option<Build> {
        Build::of(&Program::new(&self.kind))
    }

    /// In the middle of an update, there can be a program that only says what is missing. It fails at this harmless
    /// question too, and one that does not like its arguments answers it. The terminal has a `PATH` of its own, so this
    /// can be about another program, but then it changes only how soon a goal is parked.
    fn is_in_flux(&self, before: Option<&Build>, probe: &Probe) -> bool {
        let now = self.build();
        if now.as_ref() != before {
            return true;
        }
        // Another agent is never run, see `look`.
        now.is_some()
            && self.is_claude()
            && Program::new(&self.kind).finish(&["--version"], probe) != End::Exited(0)
    }

    /// Other sessions may have files in the same directory, so only one that contains the token
    /// counts. The token is in the request.
    fn session(&self, dir: &Path, token: &str, known: Option<&Path>) -> Option<PathBuf> {
        let projects = self.projects.as_ref()?;
        if token.is_empty() {
            return None;
        }
        if let Some(known) = known.filter(|known| known.is_file()) {
            return Some(known.into());
        }
        let needle = format!("`{token}`");
        let mut newest: Option<(SystemTime, PathBuf)> = None;
        for file in sessions_of(projects, dir) {
            if !contains(&file, &needle) {
                continue;
            }
            let Ok(time) = fs::metadata(&file).and_then(|data| data.modified()) else {
                continue;
            };
            if newest.as_ref().is_none_or(|(best, _)| time > *best) {
                newest = Some((time, file));
            }
        }
        newest.map(|(_, file)| file)
    }

    /// Subagents write to files of their own, so those count as well.
    fn last_record(&self, session: &Path) -> Option<i64> {
        let mut lines = last_lines(session, self.tail).unwrap_or_default();
        for file in subagents_of(session) {
            lines.extend(last_lines(&file, 20).unwrap_or_default());
        }
        // If the end holds only records without a timestamp, read the whole file.
        newest_time(lines.into_iter()).or_else(|| newest_time(all_lines(session)))
    }

    fn open_calls(&self, session: &Path) -> Vec<String> {
        let lines = last_lines(session, self.tail).unwrap_or_default();
        let records: Vec<Value> = lines.iter().filter_map(|line| record(line)).collect();
        let finished: BTreeSet<&str> = records
            .iter()
            .flat_map(|record| parts(record, "user", "tool_result"))
            .filter_map(|result| result["tool_use_id"].as_str())
            .collect();
        let open: BTreeSet<&str> = records
            .iter()
            .flat_map(|record| parts(record, "assistant", "tool_use"))
            .filter(|call| !call["id"].as_str().is_some_and(|id| finished.contains(id)))
            .map(|call| call["name"].as_str().unwrap_or("?"))
            .collect();
        open.into_iter().map(String::from).collect()
    }

    fn activity(&self, session: &Path, from: Mark, texts: bool) -> (Vec<Act>, Mark) {
        match self.projects {
            Some(_) => activity::since(session, from, texts),
            None => (Vec::new(), from),
        }
    }

    /// A request is recorded at once, but the answer only when its first call or all of it is complete, with the
    /// times at which its parts came. So the order of the lines counts and not the times. Versions before
    /// 2.1.300 do not record requests. Nobody promises this format, so whatever could end the waiting does: an
    /// answer, also one that only reports an error, a message such as the one about an interruption, and a note
    /// of the system. Messages in the queue and attachments come while the model works. Some versions write a
    /// prompt after the request that it belongs to. It is older than that, unlike an interruption.
    fn awaits_model(&self, session: &Path) -> bool {
        let lines = last_lines(session, self.tail).unwrap_or_default();
        let records = lines.iter().rev().filter_map(|line| record(line));
        // All times have the same form, so their order is that of the texts.
        let time = |record: &Value| text_of(&record["timestamp"]);
        let mut messages: Vec<Option<String>> = Vec::new();
        for record in records.filter(is_own) {
            match record["type"].as_str() {
                Some("api-request") => {
                    let asked = time(&record);
                    return messages.iter().all(|at| at.is_some() && *at < asked);
                }
                Some("user") => messages.push(time(&record)),
                Some("assistant" | "system") => return false,
                _ => {}
            }
        }
        false
    }

    /// A limit is an answer that reports an error, and for a used-up quota it says when that is over. The lines after it,
    /// such as snapshots and the local commands of a person, do not end it, but another request does. Nobody promises this
    /// format, so one of the two signs is enough. Any other error says nothing about a limit.
    fn said(&self, session: &Path) -> Option<Said> {
        let lines = last_lines(session, self.tail).unwrap_or_default();
        let mut asked_again = false;
        for record in lines.iter().rev().filter_map(|line| record(line)) {
            if !is_own(&record) {
                continue;
            }
            match record["type"].as_str() {
                Some("user") => asked_again = true,
                Some("assistant") if record["isApiErrorMessage"] == true => {
                    let is_limit =
                        record["error"] == "rate_limit" || record["apiErrorStatus"] == 429;
                    if !is_limit || asked_again {
                        return None;
                    }
                    let quota = &record["quotaLimits"];
                    let until = (quota["status"] == "rejected").then_some(&quota["resetsAt"]);
                    return Some(Said::Limit {
                        at: time_of(&record)?,
                        until: until.and_then(Value::as_i64),
                    });
                }
                // Claude Code writes some answers by itself, for example when a session goes on.
                Some("assistant") if record["message"]["model"] == "<synthetic>" => {}
                Some("assistant") => {
                    return Some(Said::Answer {
                        at: time_of(&record)?,
                    });
                }
                _ => {}
            }
        }
        None
    }

    /// The call that starts something in the background returns at once, with an id. A notification
    /// with this id, or a call that stops it, marks the end. The start can be far back, so this reads
    /// the whole file.
    fn background(&self, session: &Path) -> Background {
        const SIGNS: [&str; 5] = [
            "backgroundTaskId",
            "<task-id>",
            "TaskStop",
            "\"isAsync\"",
            "resumedAgentId",
        ];
        let mut open = Background::default();
        for line in all_lines(session) {
            if !SIGNS.iter().any(|sign| find(&line, sign)) {
                continue;
            }
            let Some(record) = record(&line) else {
                continue;
            };
            let mut ended = notified(&record.to_string());
            ended.extend(
                parts(&record, "assistant", "tool_use")
                    .filter(|call| call["name"] == "TaskStop")
                    .filter_map(|call| call["input"]["task_id"].as_str())
                    .map(String::from),
            );
            for id in &ended {
                open.commands.remove(id);
                open.agents.remove(id);
            }
            let result = &record["toolUseResult"];
            open.commands.extend(text_of(&result["backgroundTaskId"]));
            if result["isAsync"] == true {
                open.agents.extend(text_of(&result["agentId"]));
            }
            // An agent that has ended goes on when it gets another message.
            open.agents.extend(text_of(&result["resumedAgentId"]));
        }
        open
    }

    fn usage(&self, requests: &[Request]) -> Vec<Found> {
        match &self.projects {
            Some(projects) => usage::usage(projects, requests),
            None => vec![Found::Unknown; requests.len()],
        }
    }

    fn running(&self) -> Result<Vec<Running>, String> {
        conversation::running(&self.program, self.list_limit, &self.scratch)
    }

    /// One without a message may have left a title and nothing to go on with, so it does not count. And if a
    /// running session does not say which one it is, it could be any of them.
    fn ended(&self, dir: &Path, name: &str, running: &[Running]) -> Option<String> {
        if running.iter().any(|session| session.id.is_empty()) {
            return None;
        }
        let files = sessions_of(self.projects.as_ref()?, dir).into_iter();
        let files = files.filter(|file| title(file).as_deref() == Some(name));
        let ids = files.filter_map(|file| {
            let id = file.file_stem()?.to_str()?.to_string();
            let runs = running.iter().any(|session| session.id == id);
            (!runs).then_some((self.last_record(&file)?, id))
        });
        ids.max().map(|(_, id)| id)
    }

    /// Only what is in its documentation, because older versions of pefleet go on saying it. No page says that the second
    /// command refreshes the marketplace, or that an agent can reload plugins by itself.
    fn skills_update(&self) -> Option<&'static str> {
        Some(
            "run `claude plugin marketplace update pefleet` and `claude plugin update pefleet@pefleet`, and ask the person to type /reload-plugins in this session or to start it again",
        )
    }

    fn conversation(&self, conversation: &Conversation) -> (Program, Vec<String>) {
        (self.program.clone(), conversation::arguments(conversation))
    }
}

/// The name that a person has given to a session. It is recorded again and again, and the last one counts.
fn title(session: &Path) -> Option<String> {
    let lines = all_lines(session).filter(|line| find(line, "\"custom-title\""));
    let records = lines.filter_map(|line| record(&line));
    let titles = records.filter(|record| record["type"] == "custom-title");
    titles
        .last()
        .and_then(|title| text_of(&title["customTitle"]))
}

/// Is this about the agent itself, and not about one of its subagents?
fn is_own(record: &Value) -> bool {
    record["isSidechain"] != true && record["agentId"].is_null()
}

fn time_of(record: &Value) -> Option<i64> {
    seconds(record["timestamp"].as_str()?)
}

fn text_of(value: &Value) -> Option<String> {
    value.as_str().map(String::from)
}

fn project_name(dir: &Path) -> String {
    dir.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// The files of the sessions that were started in a directory. They are in one with the name of the working
/// directory as the agent saw it, which may be the path with links resolved or the path as given.
fn sessions_of(projects: &Path, dir: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = dir.canonicalize().into_iter().collect();
    if !dirs.iter().any(|resolved| resolved == dir) {
        dirs.push(dir.into());
    }
    let files = dirs.iter().map(|dir| projects.join(project_name(dir)));
    files.flat_map(|dir| sessions_in(&dir)).collect()
}

fn subagents_of(session: &Path) -> Vec<PathBuf> {
    sessions_in(&session.with_extension("").join("subagents"))
}

/// The files of sessions in a directory, sorted by name.
fn sessions_in(dir: &Path) -> Vec<PathBuf> {
    let is_session = |path: &PathBuf| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        !name.starts_with('.') && name.ends_with(".jsonl") && path.is_file()
    };
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut files: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
    files.retain(is_session);
    files.sort();
    files
}

fn find(line: &[u8], needle: &str) -> bool {
    String::from_utf8_lossy(line).contains(needle)
}

fn contains(file: &Path, needle: &str) -> bool {
    all_lines(file).any(|line| find(&line, needle))
}

/// The lines of a file, read one after the other. They are bytes, so that a character that was cut
/// off harms only its own line.
fn all_lines(file: &Path) -> impl Iterator<Item = Vec<u8>> {
    let lines = File::open(file).map(|file| BufReader::new(file).split(b'\n'));
    lines
        .into_iter()
        .flat_map(|lines| lines.map_while(Result::ok))
}

/// The last lines of a file, without reading what comes before them.
fn last_lines(path: &Path, count: usize) -> io::Result<Vec<Vec<u8>>> {
    const BLOCK: u64 = 64 * 1024;
    let mut file = File::open(path)?;
    let mut start = file.seek(SeekFrom::End(0))?;
    let mut blocks: Vec<Vec<u8>> = Vec::new();
    let mut breaks = 0;
    // One more line break than lines: the one that ends the line before them
    while start > 0 && breaks <= count {
        let size = start.min(BLOCK);
        start -= size;
        file.seek(SeekFrom::Start(start))?;
        let mut block = vec![0; size as usize];
        file.read_exact(&mut block)?;
        breaks += block.iter().filter(|byte| **byte == b'\n').count();
        blocks.push(block);
    }
    blocks.reverse();
    let bytes = blocks.concat();
    let bytes = bytes.strip_suffix(b"\n").unwrap_or(&bytes);
    let lines: Vec<&[u8]> = bytes.split(|byte| *byte == b'\n').collect();
    let last = &lines[lines.len().saturating_sub(count)..];
    Ok(last.iter().map(|line| line.to_vec()).collect())
}

fn record(line: &[u8]) -> Option<Value> {
    let line = String::from_utf8_lossy(line);
    let value = serde_json::from_str(&line).or_else(|_| serde_json::from_str(&mended(&line)));
    value.ok().filter(Value::is_object)
}

/// A line in which every escaped half of a surrogate pair that has lost its other half stands for an
/// unknown character, wherever it is. Text that was cut in the middle of an emoji begins with a second
/// half or ends with a first half, and is no reason to miss what else the record says. serde_json
/// refuses it, jq does not. The crate `pefleet-extensions` holds the same rule.
fn mended(line: &str) -> String {
    let half = |at: &str| {
        let digits = at.strip_prefix("\\u")?.get(..4)?;
        u32::from_str_radix(digits, 16).ok()
    };
    let mut mended = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest.find('\\') {
        mended.push_str(&rest[..start]);
        rest = &rest[start..];
        let length = match half(rest) {
            Some(0xd800..0xdc00) if matches!(half(&rest[6..]), Some(0xdc00..0xe000)) => 12,
            Some(0xd800..0xe000) => {
                mended.push_str("\\ufffd");
                rest = &rest[6..];
                continue;
            }
            // The backslash and what it escapes
            _ => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
        };
        mended.push_str(&rest[..length]);
        rest = &rest[length..];
    }
    mended + rest
}

/// The parts of one kind in the message of a record of one kind.
fn parts<'a>(record: &'a Value, from: &str, kind: &'a str) -> impl Iterator<Item = &'a Value> {
    let content = (record["type"] == *from)
        .then(|| record["message"]["content"].as_array())
        .flatten();
    content
        .into_iter()
        .flatten()
        .filter(move |part| part["type"] == *kind)
}

/// The ids in all `<task-id>ID</task-id>` of a text.
fn notified(text: &str) -> Vec<String> {
    text.split("<task-id>")
        .skip(1)
        .filter_map(|rest| {
            let (id, end) = rest.split_at(rest.find('<')?);
            (!id.is_empty() && end.starts_with("</task-id>")).then(|| id.to_string())
        })
        .collect()
}

fn newest_time(lines: impl Iterator<Item = Vec<u8>>) -> Option<i64> {
    lines
        .filter_map(|line| seconds(record(&line)?["timestamp"].as_str()?))
        .max()
}

/// `2026-01-31T10:20:30.123Z` in seconds since 1970. The fraction may be missing. Any other form is
/// not a time.
fn seconds(text: &str) -> Option<i64> {
    let text = text.strip_suffix('Z')?;
    let (text, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let shape = text.bytes().enumerate().all(|(i, byte)| match i {
        4 | 7 => byte == b'-',
        10 => byte == b'T',
        13 | 16 => byte == b':',
        _ => byte.is_ascii_digit(),
    });
    let digits = !fraction.is_empty() && fraction.bytes().all(|byte| byte.is_ascii_digit());
    if text.len() != 19 || !shape || !digits {
        return None;
    }
    let number = |from: usize, to: usize| text[from..to].parse::<i64>().ok();
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    // The days since 1970-01-01 in the Gregorian calendar. A year counts from March here, so that the
    // leap day is its last day.
    let (year, month) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let leap_days = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
    let days = year * 365 + leap_days + (month * 153 + 2) / 5 + day - 1 - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_read_like_jq_reads_them() {
        assert_eq!(seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(seconds("2024-02-29T12:00:00.5Z"), Some(1_709_208_000));
        assert_eq!(seconds("2026-12-13T05:59:07.123Z"), Some(1_797_141_547));
        for other in [
            "2026-12-13T05:59:07+09:00",
            "2026-12-13",
            "2026-13-01T00:00:00Z",
            "2026-12-13T05:59:07.Z",
            "ä026-12-13T05:59:0Z",
            "",
        ] {
            assert_eq!(seconds(other), None, "{other}");
        }
    }

    #[test]
    fn halves_of_emojis_alone_are_unknown_and_whole_ones_stay() {
        for (line, expected) in [
            (r#"{"t":"\ud83d\ude00"}"#, "\u{1f600}"),
            (r#"{"t":"\ude00b"}"#, "\u{fffd}b"),
            (r#"{"t":"a\ud83d"}"#, "a\u{fffd}"),
            (r#"{"t":"\ud83d a"}"#, "\u{fffd} a"),
            (r#"{"t":"\ud83d\ud83d\ude00"}"#, "\u{fffd}\u{1f600}"),
            (r#"{"t":"\ud83d\\ude00"}"#, "\u{fffd}\\ude00"),
        ] {
            let found = record(line.as_bytes()).unwrap_or_else(|| panic!("{line}"));
            assert_eq!(found["t"], expected, "{line}");
        }
    }
}
