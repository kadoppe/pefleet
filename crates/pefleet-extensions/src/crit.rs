//! Review tool: crit (https://crit.md), which shows the change in a browser. The open comments go to the worker, each with
//! its path and lines. This module knows crit, and nothing else does. What crit prints is read as version 0.25.1 prints it.
//!
//! crit starts a server for a review, in a process group of its own. That server has to end with the review, also when
//! pefleet ends the review with a signal, or the next review could find its port taken. pefleet kills everything 5 seconds
//! after its signal, so crit and then its server have to end in that time. A server that ran before is left alone.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use serde_json::Value;

use crate::answer::{Answer, End, tell};
use crate::git::Git;
use crate::jq;
use crate::json;
use crate::run;
use crate::world::World;

const CRIT: &str = "crit";
/// How long crit has to end after it was told to, before it is killed
const CRIT_PATIENCE: Duration = Duration::from_millis(1500);
/// How long its server has to end after it was told to, before it is killed
const SERVER_PATIENCE: Duration = Duration::from_millis(1500);
/// The server that a story has started has longer, unless the review was ended meanwhile.
const STORY_SERVER_PATIENCE: Duration = Duration::from_secs(5);
/// How often it looks whether crit has said more, or has ended
const LOOK: Duration = Duration::from_millis(100);
/// crit would ask gh about a pull request while it takes a story, and wait for the answer without a limit.
const TOKENS: [&str; 4] = [
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "GH_ENTERPRISE_TOKEN",
    "GITHUB_ENTERPRISE_TOKEN",
];

/// Show the change or the files in crit until the person has finished the review, and give the open comments to the worker.
pub fn run(world: &World) -> Result<Answer, End> {
    // pefleet ends this if nobody needs the review any more. Then the server of crit has to end too.
    let stopped = run::listen();
    let (from, to) = (text(world.show("FROM")?), text(world.show("TO")?));
    let (files, address) = (world.show("FILES")?, world.show("ADDRESS")?);

    // With "quiet", crit does not say which session it has opened.
    if is_quiet()? {
        let why = "Your configuration of crit has \"quiet\". pefleet needs it switched off.";
        return Err(End::Broken(why.into()));
    }
    let mut args: Vec<OsString> = vec!["--no-ignore".into()];
    if files.is_empty() {
        if !stopped.load(Ordering::Relaxed) {
            give_story(world, &from, &to, stopped)?;
        }
        args.extend(["--range".into(), format!("{from}..{to}").into()]);
    } else {
        let files = files.as_bytes().split(|byte| *byte == b'\n');
        args.extend(files.map(|file| OsString::from_vec(file.to_vec())));
    }
    if stopped.load(Ordering::Relaxed) {
        return Err(End::No);
    }

    // crit ends with 0 whatever happens, and says on its standard error what it was. The standard output is a request for an
    // agent. crit also reads a configuration in the worktree, and with --no-ignore, the worker cannot hide files from you
    // there.
    let crit = run::background(OsStr::new(CRIT), &args);
    let mut crit = crit.map_err(|error| End::Broken(format!("cannot start crit: {error}")))?;
    let mut is_told = false;
    let mut has_address = false;
    loop {
        // Asked before the look, so that the last look comes after the last word of crit
        let has_ended = crit.has_ended();
        if !has_address && let Some(found) = address_in(&String::from_utf8_lossy(crit.said())) {
            has_address = true;
            if let Err(error) = fs::write(&address, format!("{found}\n")) {
                tell(&format!(
                    "cannot write {}: {error}",
                    Path::new(&address).display()
                ));
            }
        }
        if has_ended {
            break;
        }
        if stopped.load(Ordering::Relaxed) && !is_told {
            is_told = true;
            crit.end(CRIT_PATIENCE);
            continue;
        }
        thread::sleep(LOOK);
    }
    let said = crit.finish();
    pass_on(&said);
    let said = String::from_utf8_lossy(&said);
    // Whichever way this ends from here on, the server ends too, if this review has started it.
    let mut server = Server(started(&said));
    if stopped.load(Ordering::Relaxed) {
        let why = "The review was ended before you finished it. Your comments are still in crit.";
        return Err(End::Broken(why.into()));
    }
    match &*approved(&said) {
        "true" => return Ok(Answer::Fine),
        "false" => {}
        _ => return Err(End::Broken("crit has ended without a decision.".into())),
    }

    // It also says "approved: false" if it was stopped before the end of the review. But after a real one, its server stays
    // for another round, and only then does it know the session.
    let Some(session) = session_in(&said).filter(|session| !session.is_empty()) else {
        let why = "crit has not said which session this was. Your comments are still there if you open it again.";
        return Err(End::Broken(why.into()));
    };
    let asked = run::output(
        OsStr::new(CRIT),
        &["comments", "--json", "--session", session],
    );
    let comments = match asked {
        Ok(said) if said.succeeded() => {
            pass_on(said.err.as_bytes());
            said.out
        }
        asked => {
            if let Ok(said) = asked {
                pass_on(said.err.as_bytes());
            }
            let why = "crit was stopped before you finished the review. Your comments are still there if you open it again.";
            return Err(End::Broken(why.into()));
        }
    };
    // The next review gets a server of its own, so end this one if it was started here.
    if server.0.is_some() {
        server.end();
    } else {
        tell("The server of crit ran before, so it was left running.");
    }
    let comments = for_the_worker(&comments, &to)
        .map_err(|why| End::Broken(format!("cannot read the comments of crit: {why}")))?;
    if comments.is_empty() {
        let why = "There is no open comment in crit, and no approval either.";
        return Err(End::Broken(why.into()));
    }
    Ok(Answer::Fix(comments))
}

/// The server that this review has started. It ends with the review.
struct Server(Option<u32>);

impl Server {
    fn end(&mut self) {
        if let Some(pid) = self.0.take()
            && !run::end_server(pid, SERVER_PATIENCE)
        {
            tell(&format!("The server {pid} of crit does not end."));
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.end();
    }
}

/// Does the configuration of crit say "quiet"? If crit cannot tell, it does not.
fn is_quiet() -> Result<bool, End> {
    let said = run::output(OsStr::new(CRIT), &["config"]);
    let said = said.map_err(|error| End::Broken(format!("cannot start crit: {error}")))?;
    pass_on(said.err.as_bytes());
    let quiet = json::lossy(&said.out).and_then(|config| jq::at(&config, "quiet").cloned());
    // As `jq -r .quiet` prints it, without the line ends at its end
    let quiet = quiet.map(|quiet| jq::text(&quiet));
    Ok(quiet.is_some_and(|quiet| quiet.trim_end_matches('\n') == "true"))
}

/// Give crit the story of the worker about these commits, if there is one. The worker puts it into the state directory of
/// the goal. The name of the file says which commits it is about, because crit would also take an older one if the same
/// places have changed. Without a story the review goes on.
fn give_story(world: &World, from: &str, to: &str, stopped: &AtomicBool) -> Result<(), End> {
    let stories = world.state()?.join("crit-story");
    if !stories.is_dir() {
        return Ok(());
    }
    let range = format!("{from}..{to}");
    let file = stories.join(format!("{range}.json"));
    if !file.is_file() {
        tell("The worker has written no story about exactly these commits, so crit gets none.");
        return Ok(());
    }
    tell("Giving crit the story of the worker ...");
    // crit looks at the story, and says in JSON what it leaves out. --refresh takes the place of an earlier one about the
    // same commits, and keeps the comments.
    let args: [&OsStr; 8] = [
        "story".as_ref(),
        "--no-ignore".as_ref(),
        "--range".as_ref(),
        range.as_ref(),
        "--story-file".as_ref(),
        file.as_os_str(),
        "--refresh".as_ref(),
        "--no-open".as_ref(),
    ];
    let set = [("GH_CONFIG_DIR", OsString::from("/dev/null"))];
    let said = run::output_together(OsStr::new(CRIT), &args, &TOKENS, &set);
    let (has_taken, said) = match said {
        Ok(said) => (
            said.succeeded(),
            String::from_utf8_lossy(&said.out).into_owned(),
        ),
        Err(error) => (false, format!("cannot start crit: {error}")),
    };
    let said = said.trim_end_matches('\n');
    if has_taken {
        for note in said.split('\n').filter(|line| line.starts_with("note: ")) {
            tell(note);
        }
        let left = left_out(said);
        if left != "0" {
            tell(&format!(
                "The story leaves out {left} of the changed places. crit shows them under \"Support\"."
            ));
        }
        // A story is made of changed lines, and crit does not miss a file that has none.
        let bare = without_lines(from, to)?;
        if !bare.is_empty() {
            tell(
                "No story shows these changes, because they have no lines, such as a binary file, a new name or another mode.",
            );
            tell("Files are in crit's view of the whole diff:");
            tell(&bare);
        }
    } else {
        tell(
            "crit did not take the story of the worker. The review opens all the same. crit said:",
        );
        tell(said);
    }
    // This has started a server, and opened nothing. crit keeps the story, so end that one, and let the review begin with
    // its own.
    let Some(pid) = started(said) else {
        return Ok(());
    };
    let patience = match stopped.load(Ordering::Relaxed) {
        true => SERVER_PATIENCE,
        false => STORY_SERVER_PATIENCE,
    };
    if !run::end_server(pid, patience) {
        tell(&format!(
            "The server {pid} of crit does not end. If the review does not open, start it again."
        ));
    }
    Ok(())
}

/// How many places the story leaves out, as crit says in JSON, and as `jq -r '.missing // [] | length'` prints it
fn left_out(said: &str) -> String {
    let objects: Vec<&str> = said
        .split('\n')
        .filter(|line| line.starts_with('{'))
        .collect();
    let objects = objects.join("\n");
    let mut counts = vec![];
    for value in serde_json::Deserializer::from_str(&objects).into_iter::<Value>() {
        let Ok(value) = value else { break };
        let missing = jq::get(&value, &["missing"]);
        let missing = match jq::is_true(missing) {
            true => missing.clone(),
            false => Value::Array(vec![]),
        };
        let Some(count) = jq::length_of(&missing) else {
            break;
        };
        counts.push(count.to_string());
    }
    match counts.join("\n") {
        none if none.is_empty() => "0".into(),
        counts => counts,
    }
}

/// The changed files without changed lines, such as a binary file, a new name or another mode, one on each line
fn without_lines(from: &str, to: &str) -> Result<String, End> {
    let git = Git::plain();
    let mut bare = vec![];
    let numbers = git.ask(&["diff-tree", "-r", "-M", "--numstat", from, to])?;
    pass_on(numbers.err.as_bytes());
    for line in String::from_utf8_lossy(&numbers.out).lines() {
        // Unknown numbers for a binary file, no lines for the others. Both are tried, as `sed` does.
        let mut line = line;
        if let Some(rest) = after_two(line, '-') {
            bare.push(rest.to_string());
            line = rest;
        }
        if let Some(rest) = after_two(line, '0') {
            bare.push(rest.to_string());
        }
    }
    let summary = git.ask(&["diff-tree", "-r", "-M", "--summary", from, to])?;
    pass_on(summary.err.as_bytes());
    for line in String::from_utf8_lossy(&summary.out).lines() {
        if let Some(rest) = line.strip_prefix(" mode change") {
            bare.push(format!("mode change{rest}"));
        }
    }
    let bare = bare.join("\n");
    Ok(bare.trim_end_matches('\n').into())
}

/// What follows the two columns of numbers if both are this sign: what `s/^-.-.//` leaves
fn after_two(line: &str, sign: char) -> Option<&str> {
    let mut chars = line.char_indices();
    let is = |found: Option<(usize, char)>| found.is_some_and(|(_, c)| c == sign);
    if !is(chars.next()) || chars.next().is_none() || !is(chars.next()) {
        return None;
    }
    let (at, c) = chars.next()?;
    Some(&line[at + c.len_utf8()..])
}

/// The ID of the server that crit has started, if it was not there before: from the first line `Started ... PID <n>)`
fn started(said: &str) -> Option<u32> {
    let pid = said.split('\n').find_map(|line| {
        let rest = line.strip_prefix("Started ")?;
        // The last "PID " that only digits and ")" follow
        let mut end = rest.len();
        while let Some(at) = rest[..end].rfind("PID ") {
            let after = &rest[at + 4..];
            let behind = after.trim_start_matches(|c: char| c.is_ascii_digit());
            if behind.starts_with(')') {
                return Some(&after[..after.len() - behind.len()]);
            }
            end = at;
        }
        None
    })?;
    // 0 or more than an ID can be would be taken for a group by `kill`.
    let pid: u32 = pid.parse().ok()?;
    (pid > 0 && i32::try_from(pid).is_ok()).then_some(pid)
}

/// The address of the review, from the first line that says `<Word> ... crit daemon at <address> ...`
fn address_in(said: &str) -> Option<&str> {
    let found = said.split('\n').find_map(|line| {
        let mut chars = line.chars();
        if !chars.next()?.is_ascii_uppercase() {
            return None;
        }
        let word = chars
            .as_str()
            .trim_start_matches(|c: char| c.is_ascii_lowercase());
        let rest = word.strip_prefix(' ')?;
        // The last "crit daemon at " that a word and a blank follow
        let mut end = rest.len();
        while let Some(at) = rest[..end].rfind("crit daemon at ") {
            let after = &rest[at + "crit daemon at ".len()..];
            if let Some(blank) = after.find(' ') {
                return Some(&after[..blank]);
            }
            end = at;
        }
        None
    })?;
    // An empty one is none, and stays the first that was found.
    (!found.is_empty()).then_some(found)
}

/// The session of the review, from the first line that has `(session <hex>`
fn session_in(said: &str) -> Option<&str> {
    said.split('\n').find_map(|line| {
        let at = line.rfind("(session ")?;
        let after = &line[at + "(session ".len()..];
        let end = after
            .find(|c: char| !matches!(c, '0'..='9' | 'a'..='f'))
            .unwrap_or(after.len());
        Some(&after[..end])
    })
}

/// What crit says about the decision: `true` or `false`, or anything else if it says nothing or more than once
fn approved(said: &str) -> String {
    let said = said
        .split('\n')
        .filter_map(|line| line.strip_prefix("approved: "));
    let said: Vec<&str> = said.collect();
    said.join("\n").trim_end_matches('\n').into()
}

/// The comments that are not resolved, one in each line, as the worker should read them. One can be about a single commit
/// that was chosen in crit. They are read as `jq` read them, and anything that does not fit is no answer.
fn for_the_worker(comments: &[u8], commit: &str) -> Result<String, String> {
    let text = String::from_utf8_lossy(comments);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut lines = vec![];
    for value in serde_json::Deserializer::from_str(text).into_iter::<Value>() {
        let value = value.map_err(|error| error.to_string())?;
        let all = jq::each(&value).ok_or("they are no list")?;
        for comment in all {
            lines.push(line(comment, commit).ok_or_else(|| format!("{comment}"))?);
        }
    }
    Ok(lines.join("\n"))
}

/// One comment, or nothing if it does not have the form of one
fn line(comment: &Value, commit: &str) -> Option<String> {
    let at = |key: &str| jq::at(comment, key);
    let place = if jq::same(at("scope")?, &Value::from("line")) {
        let (start, end) = (at("start_line")?, at("end_line")?);
        let mut place = format!("{}:{}", jq::text(at("path")?), jq::text(start));
        if jq::compare(end, start).is_gt() {
            place += &format!("-{}", jq::text(end));
        }
        if jq::same(at("side")?, &Value::from("old")) {
            place += " (in the old version)";
        }
        place
    } else {
        match or(at("path")?, &Value::from("In general")) {
            Value::String(path) => path.clone(),
            _ => return None,
        }
    };
    let sha = at("head_sha")?;
    let place = if commit.is_empty() || jq::same(sha, &Value::from(commit)) {
        place
    } else if jq::is_true(sha) {
        format!("{place} (in commit {})", jq::text(sha))
    } else {
        format!("{place} (not about a commit)")
    };
    let mut line = format!("- {place}: ");
    let quote = at("quote")?;
    if !jq::same(or(quote, &Value::from("")), &Value::from("")) {
        line += &format!("about \"{}\": ", indented(quote)?);
    }
    line += &indented(at("body")?)?;
    let replies = or(at("replies")?, &Value::Array(vec![])).clone();
    for reply in jq::each(&replies)? {
        line += &format!("\n  Reply: {}", indented(jq::at(reply, "body")?)?);
    }
    Some(line)
}

/// `//` of jq: the value, or the other one if it is `null` or `false`
fn or<'a>(value: &'a Value, other: &'a Value) -> &'a Value {
    match jq::is_true(value) {
        true => value,
        false => other,
    }
}

/// A text, with its lines indented below the first one
fn indented(text: &Value) -> Option<String> {
    let text = text.as_str()?.replace('\r', "");
    Some(text.replace('\n', "\n  "))
}

/// Commits have names of ASCII.
fn text(value: OsString) -> String {
    value.to_string_lossy().into()
}

/// Say on the standard error what another program has said there.
fn pass_on(said: &[u8]) {
    let _ = io::stderr().write_all(said);
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_a_server_that_was_started_here_is_ended() {
        let said = "Connected to crit daemon at http://localhost:1 (session 2a, PID 7)\nStarted crit daemon at http://localhost:2 (session 2a, PID 12)";
        assert_eq!(started(said), Some(12));
        assert_eq!(started("Connected to crit daemon (PID 7)"), None);
        assert_eq!(started("Started (PID 4) and PID 5) x"), Some(5));
        assert_eq!(started("Started (PID 4) and PID 5x"), Some(4));
        // The first line counts, also if it has no number.
        assert_eq!(started("Started (PID )\nStarted (PID 3)"), None);
        // kill would take these for a whole group.
        for none in [
            "Started PID 0)",
            "Started PID 4294967295)",
            "Started PID -1)",
        ] {
            assert_eq!(started(none), None, "{none}");
        }
    }

    #[test]
    fn the_address_is_in_the_first_line_that_names_it() {
        let said = "note\nConnected to crit daemon at http://localhost:1 (session 2a)\nStarted crit daemon at http://x y";
        assert_eq!(address_in(said), Some("http://localhost:1"));
        assert_eq!(address_in("started crit daemon at http://a b"), None);
        assert_eq!(address_in("Started crit daemon at http://a"), None);
        assert_eq!(
            address_in("S crit daemon at a crit daemon at b c"),
            Some("b")
        );
        assert_eq!(
            address_in("Started crit daemon at  x\nStarted crit daemon at y z"),
            None
        );
    }

    #[test]
    fn the_session_and_the_decision_are_read_as_crit_says_them() {
        assert_eq!(session_in("x (session 2a8e, PID 4)"), Some("2a8e"));
        assert_eq!(session_in("x (session X)\n(session 2a)"), Some(""));
        assert_eq!(session_in("nothing"), None);
        assert_eq!(approved("a\napproved: true\n\nSession: 2"), "true");
        assert_eq!(approved("approved: true\napproved: true"), "true\ntrue");
        assert_eq!(approved("approved:true"), "");
    }

    #[test]
    fn what_a_story_leaves_out_is_counted_as_jq_counts_it() {
        assert_eq!(left_out(r#"{"ok":true}"#), "0");
        assert_eq!(left_out("x\n{\"missing\":[1,2]}\nnote"), "2");
        assert_eq!(left_out(r#"{"missing":null}"#), "0");
        assert_eq!(left_out(r#"{"missing":"ab"}"#), "2");
        assert_eq!(left_out("{\"missing\":[1]}\n{\"missing\":[]}"), "1\n0");
        assert_eq!(left_out("{\"missing\":true}\n{\"missing\":[1]}"), "0");
        assert_eq!(left_out("{broken"), "0");
    }

    #[test]
    fn a_change_without_lines_has_two_signs_before_it() {
        assert_eq!(after_two("-\t-\tbin", '-'), Some("bin"));
        assert_eq!(after_two("0\t0\ta => b", '0'), Some("a => b"));
        assert_eq!(after_two("1\t0\ta", '0'), None);
        assert_eq!(after_two("0\t0", '0'), None);
    }

    #[test]
    fn a_comment_is_read_as_jq_read_it() {
        let comment = json!({"scope": "line", "path": "a", "start_line": 2, "end_line": 3, "body": "b", "head_sha": "c"});
        assert_eq!(line(&comment, "c").unwrap(), "- a:2-3: b");
        assert_eq!(line(&comment, "").unwrap(), "- a:2-3: b");
        assert_eq!(line(&comment, "d").unwrap(), "- a:2-3 (in commit c): b");
        assert_eq!(line(&json!(null), ""), None);
        assert_eq!(line(&json!({"body": "x"}), "").unwrap(), "- In general: x");
        assert_eq!(for_the_worker(b"[]", "").unwrap(), "");
        let two = br#"[{"body": "1"}] {"x": {"body": "2"}}"#;
        assert_eq!(
            for_the_worker(two, "").unwrap(),
            "- In general: 1\n- In general: 2"
        );
        assert!(for_the_worker(b"[{\"body\": \"1\"}] x", "").is_err());
        assert!(for_the_worker(b"1", "").is_err());
    }
}
