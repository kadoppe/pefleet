//! What Claude Code records about its sessions.
//!
//! It appends to one file per session: `<projects>/<working directory with everything but letters and
//! digits replaced by ->/<session id>.jsonl`. Each line is a record, and messages and tool results
//! carry a timestamp. The modification time of the file says nothing about the last activity, because
//! bookkeeping records without a timestamp change it too.
//!
//! The scripts of the skill `give-feedback` in `claude-plugin/` know this format too, for what a person has typed.
//!
//! The last line may still be written, so a malformed line cannot confirm that a reply has ended.

mod activity;
mod confirmation;
mod conversation;
mod login;
mod usage;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use super::program::{End, Program};
use super::records::{all_lines, contains, find, last_lines, record, seconds};
use super::reports;
use super::{
    Act, Background, Build, Conversation, Found, Harness, LaunchSpec, Login, Look, Mark, Permit,
    PersonalAgent, Probe, Request, Running, Said, last_words, not_found, version_in,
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
    /// Does this kind of agent stand for Claude Code? Herdr's kind and Rex's command name it.
    pub fn is_kind(kind: &str) -> bool {
        Path::new(kind)
            .file_name()
            .is_some_and(|name| name == COMMAND)
    }

    /// The sessions that run now, wherever on this machine.
    pub fn running(&self) -> Result<Vec<Running>, String> {
        conversation::running(&self.program, self.list_limit, &self.scratch)
    }

    /// The latest session with this name that was started in this directory and is none of the running ones. One
    /// without a message may have left a title and nothing to go on with, so it does not count. And if a running session
    /// does not say which one it is, it could be any of them.
    pub fn ended(&self, dir: &Path, name: &str, running: &[Running]) -> Option<String> {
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
}

impl PersonalAgent for ClaudeCode {
    fn prepare(
        &self,
        cwd: &Path,
        name: &str,
        briefing: &str,
        words: &[&str],
    ) -> Result<Conversation, String> {
        let (resume, warning) = match self.running() {
            Ok(running) => {
                if let Some(session) = running.iter().find(|session| session.name == name) {
                    return Ok(Conversation::AlreadyRunning(session.clone()));
                }
                (self.ended(cwd, name, &running), None)
            }
            // A second process in a session that is still running would damage it.
            Err(why) => (
                None,
                Some(format!("{why}, so it does not resume an earlier one")),
            ),
        };
        let args = conversation::arguments(&conversation::Arguments {
            name,
            briefing,
            resume: resume.as_deref(),
            words,
        });
        Ok(Conversation::Start {
            program: self.program.clone(),
            args,
            warning,
        })
    }

    /// What to do so that a running session gets the newest skills of pefleet, as the end of a sentence such as "after a
    /// yes, ...". Only what is in its documentation, because older versions of pefleet go on saying it. No page says that
    /// the second command refreshes the marketplace, or that an agent can reload plugins by itself.
    fn skills_update(&self) -> &'static str {
        "run `claude plugin marketplace update pefleet` and `claude plugin update pefleet@pefleet`, and ask the person to type /reload-plugins in this session or to start it again"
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

/// Does the screen show the question whether to trust the folder? 2.1.352 heads it with "Quick safety check: Is this a project
/// you created or one you trust?" and offers "Yes, I trust this folder and its repository". Older versions asked "Do you
/// trust the files in this folder?". A terminal may break the lines at any blank.
fn asks_trust(screen: &str) -> bool {
    let words = screen.split_whitespace().collect::<Vec<_>>().join(" ");
    let words = words.to_lowercase();
    [
        "a project you created or one you trust",
        "i trust this folder",
        "trust the files in this folder",
    ]
    .iter()
    .any(|question| words.contains(question))
}

fn asker(id: &str) -> Option<String> {
    let fine = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let sound = (1..=64).contains(&id.len()) && id.chars().all(fine);
    sound.then(|| format!("{COMMAND}:{id}"))
}

impl Harness for ClaudeCode {
    fn look(&self, probe: &Probe) -> Look {
        let (kind, program) = (&self.kind, Program::new(&self.kind));
        let Some(path) = program.find() else {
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
        let args = self.launch(Some(own_args), &[]).args;
        login::login(&Program::new(&self.kind), &args, dir, main, probe)
    }

    /// The trust and the permissions are not read from the files of the agent. They come from several places, so a
    /// part of them proves nothing.
    fn to_look_at(&self, dir: &Path, login: &Login) -> String {
        let (kind, dir) = (&self.kind, dir.display());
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

    fn question_at_start(&self, screen: &str) -> Option<String> {
        asks_trust(screen).then(|| {
            "the agent asks whether to trust the folder and its repository. Claude Code asks that once for each repository, and only a person can answer it".into()
        })
    }

    /// `--allowedTools` adds to the settings of the person and to the same option in their arguments, and what they deny
    /// stays denied (tried with 2.1.347). It is one word with a `=`, because without that it would take the words after it.
    ///
    /// Nobody promises what a second `--settings` does to the first, so there are none if the person has their own.
    fn launch(&self, own_args: Option<&str>, allowed: &[Permit]) -> LaunchSpec {
        let own = own_args.unwrap_or_default().split_whitespace();
        let words = self.args.split_whitespace().chain(own);
        let words: Vec<String> = words.map(String::from).collect();
        let settings = !reports::has_settings(&words);
        let allowed = allowed.iter().filter_map(rule);
        let allowed = allowed.map(|rule| format!("--allowedTools={rule}"));
        LaunchSpec {
            kind: self.kind.clone(),
            args: words.into_iter().chain(allowed).collect(),
            settings: settings.then(no_suggestions),
            reports: true,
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
        now.is_some() && Program::new(&self.kind).finish(&["--version"], probe) != End::Exited(0)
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

    fn confirmation<'a>(
        &'a self,
        dir: &Path,
        session: Option<&Path>,
        mark: Option<&str>,
        text: &'a str,
    ) -> Option<Box<dyn FnMut() -> bool + 'a>> {
        confirmation::watch(self.projects.as_ref()?, dir, session, mark, text)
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
        if !open.commands.is_empty() {
            open.finished = finished_reply(session, self.tail);
        }
        open
    }

    fn usage(&self, requests: &[Request]) -> Vec<Found> {
        match &self.projects {
            Some(projects) => usage::usage(projects, requests),
            None => vec![Found::Unknown; requests.len()],
        }
    }
}

/// Only the last turn counts. Stop at any sign of newer work, including a partial line.
fn finished_reply(session: &Path, tail: usize) -> Option<String> {
    let lines = last_lines(session, tail).ok()?;
    let mut ended = false;
    for line in lines.iter().rev() {
        let entry = record(line)?;
        if !is_own(&entry) {
            return None;
        }
        match entry["type"].as_str()? {
            "mode" | "file-history-snapshot" => continue,
            "system" if !ended && entry["subtype"] == "turn_duration" => ended = true,
            "assistant" if ended && entry["isApiErrorMessage"] != true => {
                let message = &entry["message"];
                if message["role"] != "assistant" || message["model"] == "<synthetic>" {
                    return None;
                }
                let content = &message["content"];
                if let Some(text) = content.as_str() {
                    return Some(text.into());
                }
                let mut texts = Vec::new();
                for part in content.as_array()? {
                    if part["type"] != "text" {
                        return None;
                    }
                    texts.push(part["text"].as_str()?);
                }
                return Some(texts.join("\n"));
            }
            _ => return None,
        }
    }
    None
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
    project_dirs(projects, dir)
        .flat_map(|dir| sessions_in(&dir))
        .collect()
}

fn project_dirs(projects: &Path, dir: &Path) -> impl Iterator<Item = PathBuf> {
    let mut dirs: Vec<PathBuf> = dir.canonicalize().into_iter().collect();
    if !dirs.iter().any(|resolved| resolved == dir) {
        dirs.push(dir.into());
    }
    dirs.into_iter()
        .map(|dir| projects.join(project_name(&dir)))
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
