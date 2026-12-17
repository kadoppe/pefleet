//! Check of an issue: it says what a worker needs to know. `pefleet add --from` calls this with `look` and the issue as JSON
//! on standard input. It never prints what is in the issue, because strangers can have written that. `docs/ISSUES.md` has the
//! questions and the answers.
//!
//! It reads the text as the script did, which `examples/extensions/issue/form` still is: in bytes, where only a blank and a
//! tab are blank, and only ASCII letters have a lower case.

use serde_json::Value;

use crate::answer::{Answer, End};
use crate::json;
use crate::world::World;

/// One heading per line, and what belongs below it
const PARTS: &[&str] = &[
    "Done when: how somebody can check that the work is done",
    "Out of scope: what is near, and not part of it",
    "Already decided: what is settled, and why",
];
/// Not every issue has this one, so nobody hears that it is missing. More words can follow.
const OPTIONAL: &str = "Open questions";
/// Whatever is not below one of these is about the problem.
const PROBLEM: &str = "The problem: what is in the way today, with what was seen";

pub fn form(world: &World) -> Result<Answer, End> {
    let question = world.input()?;
    if world
        .args()
        .into_iter()
        .next()
        .is_none_or(|argument| argument != "look")
    {
        let usage = r#"usage: form look, with {"issue": {"text": "..."}} on standard input"#;
        return Err(End::Broken(usage.into()));
    }
    // The message says nothing of the question, because strangers can have written all of it.
    let question = json::lossy(&question);
    let text = question
        .as_ref()
        .and_then(|question| question.get("issue")?.get("text"));
    let Some(Value::String(text)) = text else {
        return Err(End::Broken("there is no issue.text".into()));
    };
    let missing = missing(text);
    match missing.is_empty() {
        true => Ok(Answer::Fine),
        false => Ok(Answer::Fix(missing.join("\n"))),
    }
}

/// Where a line is
#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// Below no heading of these, so it is about the problem
    Problem,
    /// Below one of `PARTS`
    Known(usize),
    Optional,
}

/// What the text lacks, as lines of `PARTS`, after `PROBLEM` if that is missing too
fn missing(text: &str) -> Vec<&'static str> {
    // The shell left out a NUL, and the line ends at the end.
    let text = text.replace('\0', "");
    let text = text.trim_end_matches('\n');
    let known: Vec<String> = PARTS
        .iter()
        .map(|part| lower(part.split(':').next().unwrap_or(part)))
        .collect();
    let optional = lower(OPTIONAL);

    let (mut part, mut top) = (Part::Problem, 0);
    let mut about = false;
    let mut has = vec![false; PARTS.len()];
    let mut comment = false;
    // Between two fences is code, such as the output of a command, where # begins no heading.
    let mut fence: Option<(u8, usize)> = None;
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let line = match fence {
            None => visible(line, &mut comment),
            Some(_) => line.to_string(),
        };
        // The second fence is at least as long as the first and has nothing behind it. With a backtick behind the first,
        // it is code within a line.
        if indented(&line).is_some_and(|rest| rest.starts_with("```") || rest.starts_with("~~~")) {
            let mark = line.trim_start_matches(' ');
            let sign = mark.as_bytes()[0];
            let size = mark.bytes().take_while(|&byte| byte == sign).count();
            let behind = &mark[size..];
            match fence {
                None if sign == b'~' || !behind.contains('`') => {
                    fence = Some((sign, size));
                    continue;
                }
                Some((open, least)) if open == sign && size >= least && is_blank(behind) => {
                    fence = None;
                    continue;
                }
                _ => {}
            }
        }
        // A part ends at the next heading that is not below its own.
        if fence.is_none() && is_heading(&line) {
            let line = line.trim_start_matches(' ');
            let level = line.bytes().take_while(|&byte| byte == b'#').count();
            let title = heading(&line[level..]);
            if let Some(index) = known.iter().position(|name| *name == title) {
                (part, top) = (Part::Known(index), level);
            } else if !optional.is_empty() && title.starts_with(&optional) {
                (part, top) = (Part::Optional, level);
            } else if level <= top {
                (part, top) = (Part::Problem, 0);
            }
            continue;
        }
        // GitHub writes "_No response_" for a field that was left empty.
        let content = line.trim_matches([' ', '\t']);
        if content.is_empty() || content == "_No response_" {
            continue;
        }
        match part {
            Part::Problem => about = true,
            Part::Known(index) => has[index] = true,
            Part::Optional => {}
        }
    }
    let problem = (!about).then_some(PROBLEM);
    let parts = PARTS.iter().zip(has).filter(|(_, has)| !has);
    problem
        .into_iter()
        .chain(parts.map(|(part, _)| *part))
        .collect()
}

/// The line without what is behind up to three blanks, if there are not more
fn indented(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches(' ');
    (line.len() - rest.len() <= 3).then_some(rest)
}

/// Up to three blanks, one `#` or more, and a blank or a tab. Seven are no heading.
fn is_heading(line: &str) -> bool {
    let Some(rest) = indented(line) else {
        return false;
    };
    let level = rest.bytes().take_while(|&byte| byte == b'#').count();
    (1..7).contains(&level) && rest[level..].starts_with([' ', '\t'])
}

/// The title of a heading, without what decorates it, in lower case
fn heading(title: &str) -> String {
    let title = title.trim_start_matches([' ', '\t', '*']);
    lower(title.trim_end_matches([' ', '\t', '#', ':', '*']))
}

fn lower(text: &str) -> String {
    text.to_ascii_lowercase()
}

fn is_blank(text: &str) -> bool {
    text.bytes().all(|byte| byte == b' ' || byte == b'\t')
}

/// The line without its comments. One that begins a line can go on over several, as in templates.
fn visible(line: &str, comment: &mut bool) -> String {
    let mut line = line.to_string();
    if *comment {
        let Some(end) = line.find("-->") else {
            return String::new();
        };
        *comment = false;
        line.drain(..end + 3);
    }
    while let Some(start) = line.find("<!--") {
        // "<!-->" ends where it begins.
        if let Some(end) = line[start..].find("-->") {
            line.drain(start..start + end + 3);
        } else {
            if indented(&line).is_some_and(|rest| rest.starts_with("<!--")) {
                *comment = true;
                line.clear();
            }
            break;
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comment_is_left_out() {
        let mut comment = false;
        assert_eq!(visible("a <!-- b --> c <!--> d", &mut comment), "a  c  d");
        assert!(!comment);
        assert_eq!(visible("a <!-- b", &mut comment), "a <!-- b");
        assert!(!comment);
        assert_eq!(visible("   <!-- b", &mut comment), "");
        assert!(comment);
        assert_eq!(visible("x", &mut comment), "");
        assert_eq!(visible("x --> y <!-- z --> w", &mut comment), " y  w");
        assert!(!comment);
        assert_eq!(visible("<!-- a --> <!-- b", &mut comment), "");
        assert!(comment);
    }

    #[test]
    fn a_heading_has_a_blank_behind_its_signs() {
        for heading in ["# a", "   ###### a", "##\ta", "# "] {
            assert!(is_heading(heading), "{heading}");
        }
        for other in ["#a", "    # a", "####### a", "#", " ", "\t# a"] {
            assert!(!is_heading(other), "{other}");
        }
        assert_eq!(heading(" **Done When**: ##"), "done when");
        assert_eq!(heading("* : *"), "");
        assert_eq!(heading("ÄBC"), "Äbc");
    }
}
