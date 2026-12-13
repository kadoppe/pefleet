//! Keeps the layers of the program. This reads the source and runs nothing.
//!
//! A part may use what is further in, and does not know what is further out. So a change further out, such as
//! another terminal or a new option, stays there. From the inside out:
//!
//! - The kernel, a crate of its own, has the rules. It gets facts and answers with a decision. It opens no file,
//!   starts no program, looks at no clock, and knows no tool by name.
//! - In `crates/pefleet`, [`LAYERS`] has the rest. A module may use those in its own row and in the rows above.
//! - Each file in `drivers/` that is in [`DRIVERS`] knows one tool, and nobody else knows the name of that tool.
//!   `settings.rs` picks the driver. All others use it through a trait in `drivers/mod.rs`.
//!
//! When this fails, the message says what to do. The program does not follow these rules everywhere yet.
//! [`NAMED`] and [`EXCEPTIONS`] have what is left, and are there to become shorter. If your change really needs
//! a larger number or another exception, put it there, and a review will see it.
//!
//! This cannot see what a thing means, for example that one answer stands for two different facts. A review has
//! to look for that.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// The modules of `crates/pefleet/src`, innermost first. `lib.rs` and `main.rs` are in no row and are not read.
/// A row may have a module that does not exist yet.
const LAYERS: &[&[&str]] = &[
    // Base: needs nothing else of pefleet
    &["flock", "stop", "store", "values"],
    // Drivers: carry out what they are told, and know neither the queue nor the settings
    &["drivers"],
    // Setting: where the state is and what the person has set. Picks the drivers
    &["files", "place", "project", "settings"],
    // Facts: find out what the kernel asks for, without judging it
    &["checks", "extension", "facts", "request"],
    // Orchestrator: carries out the decisions of the kernel
    &[
        "chain",
        "engine",
        "launch",
        "queue_check",
        "rounds",
        "setup",
        "verdicts",
    ],
    // Commands: what a person types and reads. First what several of them share, and those that use no other
    &["list", "options", "times", "wait"],
    &["adopt", "allow", "doctor", "orchestrate"],
    &["commands"],
];

/// The files in `drivers/` that know one tool each. A directory with the same name belongs to the file.
const DRIVERS: &[&str] = &[
    "claude", "desktop", "github", "herdr", "reports", "rex", "tmux", "worktree",
];

/// The other files in `drivers/`. Everybody may use these.
const HELPERS: &[&str] = &["delivery", "git", "mod", "processes", "program"];

/// The names that only a driver may contain, in any case. `rex` counts only where no letter is next to it, because
/// of words like "regex".
const NAMES: &[&str] = &["claude", "herdr", "osascript", "rex", "tmux"];

/// What the kernel must not use of `std`
const OUTSIDE: &[&str] = &["env", "fs", "io", "net", "process", "thread", "time"];

/// How many lines outside of the drivers have one of the [`NAMES`]. All other files have none.
const NAMED: &[(&str, usize)] = &[
    ("crates/pefleet-kernel/src/problems.rs", 1),
    ("crates/pefleet/src/adopt.rs", 23),
    ("crates/pefleet/src/commands.rs", 3),
    ("crates/pefleet/src/drivers/mod.rs", 3), // one `pub mod` for each driver
    ("crates/pefleet/src/settings.rs", 28),
];

/// Who uses something against the rules: the module, what it uses, and why that is so
const EXCEPTIONS: &[(&str, &str, &str)] = &[
    (
        "adopt",
        "commands",
        "both read the same options, which have no module of their own yet",
    ),
    (
        "launch",
        "drivers::worktree",
        "PlainDirectory is the workspace of a goal without a worktree, and needs no setting",
    ),
];

const HERE: &str = "crates/pefleet/tests/layers.rs";
const PROGRAM: &str = "crates/pefleet/src/";
const KERNEL: &str = "crates/pefleet-kernel/src/";

#[test]
fn every_part_uses_only_what_is_further_in() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for entry in fs::read_dir(root.join("crates")).unwrap() {
        let source = entry.unwrap().path().join("src");
        if source.is_dir() {
            collect(&root, &source, &mut files);
        }
    }
    files.sort();
    let problems = check(&files, NAMED, EXCEPTIONS);
    assert!(
        problems.is_empty(),
        "The source breaks the rules about layers. The top of {HERE} explains them.\n\n{}\n",
        problems.join("\n\n")
    );
}

/// All Rust files below a directory, with their path from the top of the repository
fn collect(root: &Path, dir: &Path, files: &mut Vec<(String, String)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(root, &path, files);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            files.push((name.into(), fs::read_to_string(&path).unwrap()));
        }
    }
}

fn check(
    files: &[(String, String)],
    named: &[(&str, usize)],
    exceptions: &[(&str, &str, &str)],
) -> Vec<String> {
    let mut problems = Vec::new();
    let mut names = BTreeMap::new();
    let mut needed = BTreeSet::new();
    for (file, text) in files {
        let text = code(text);
        if let Some(inside) = file.strip_prefix(PROGRAM) {
            if ["lib.rs", "main.rs"].contains(&inside) {
                continue;
            }
            let module: Vec<&str> = inside.trim_end_matches(".rs").split('/').collect();
            check_place(file, &module, &mut problems);
            check_uses(file, &module, &text, exceptions, &mut needed, &mut problems);
            if module[0] == "drivers" && DRIVERS.contains(&module[1]) {
                continue;
            }
        } else if file.starts_with(KERNEL) {
            for (line, path) in paths(&text, "std") {
                if let Some(part) = path.first().filter(|part| OUTSIDE.contains(part)) {
                    problems.push(format!(
                        "{file}:{line} uses std::{part}. The kernel only decides: the same input always gives the same answer. Let the caller in crates/pefleet look it up and pass it in with the event, or return an effect that says what to do."
                    ));
                }
            }
        }
        names.insert(file.as_str(), lines_with_names(&text));
    }
    let all: BTreeSet<&str> = named.iter().map(|(file, _)| *file).collect();
    for file in all
        .into_iter()
        .chain(names.keys().copied())
        .collect::<BTreeSet<_>>()
    {
        let found = names.get(file).map_or(&[][..], Vec::as_slice);
        let known = named.iter().find(|(name, _)| *name == file);
        problems.extend(check_names(
            file,
            found,
            known.map_or(0, |(_, count)| *count),
        ));
    }
    for (from, to, _) in exceptions {
        if !needed.contains(&(*from, *to)) {
            problems.push(format!(
                "`{from}` does not use `{to}` any more. Good. Remove that line from EXCEPTIONS in {HERE}, so that it stays this way."
            ));
        }
    }
    problems
}

/// Is the module in a row?
fn check_place(file: &str, module: &[&str], problems: &mut Vec<String>) {
    let name = module[0];
    if row(name).is_none() {
        problems.push(format!(
            "{file}: nobody has said yet what the module `{name}` may use. Add it to LAYERS in {HERE}: below all modules that it uses, and above or next to those that use it."
        ));
    }
    if name == "drivers" && !DRIVERS.contains(&module[1]) && !HELPERS.contains(&module[1]) {
        let name = module[1];
        problems.push(format!(
            "{file}: nobody has said yet whether `{name}` is a driver. If it knows one tool, add `{name}` to DRIVERS in {HERE}, and the name of the tool to NAMES. If it helps with any tool, add it to HELPERS."
        ));
    }
}

fn row(module: &str) -> Option<usize> {
    LAYERS.iter().position(|row| row.contains(&module))
}

/// Does the module use only what is further in, and no driver directly?
fn check_uses<'a>(
    file: &str,
    module: &[&str],
    text: &str,
    exceptions: &[(&'a str, &'a str, &str)],
    needed: &mut BTreeSet<(&'a str, &'a str)>,
    problems: &mut Vec<String>,
) {
    let from = module[0];
    let mut found = BTreeSet::new();
    for (line, path) in paths_from_the_top(module, text) {
        let Some(to) = path.first() else { continue };
        if let (Some(mine), Some(other)) = (row(from), row(to))
            && other > mine
        {
            found.insert((to.to_string(), line));
        }
        if let ["drivers", driver, ..] = path[..]
            && DRIVERS.contains(&driver)
            && !["drivers", "settings"].contains(&from)
        {
            found.insert((format!("drivers::{driver}"), line));
        }
    }
    for (to, line) in found {
        let exception = exceptions.iter().find(|(a, b, _)| *a == from && *b == to);
        if let Some((from, to, _)) = exception {
            needed.insert((from, to));
        } else if to.starts_with("drivers::") {
            problems.push(format!(
                "{file}:{line} uses `{to}`. Only settings.rs picks a driver, so that all others work with any of them. Get it from `Settings`, and use it through its trait in drivers/mod.rs. If the trait cannot do what you need, extend the trait. If this has to wait, add it to EXCEPTIONS in {HERE}, with the reason."
            ));
        } else {
            problems.push(format!(
                "{file}:{line} uses `{to}`, but `{to}` is further out than `{from}`: it may use `{from}`, and not the other way round. Move what both need into `{from}` or into a module that is further in, or let the caller pass it in. If this has to wait, add it to EXCEPTIONS in {HERE}, with the reason."
            ));
        }
    }
}

/// Has the file as many lines with names of tools as we know of?
fn check_names(file: &str, found: &[(usize, &str)], known: usize) -> Option<String> {
    let count = found.len();
    if count < known {
        let change = match count {
            0 => "Remove its line from".into(),
            _ => format!("Lower its number to {count} in"),
        };
        return Some(format!(
            "{file} has fewer lines with the name of a tool than before: {count} and not {known}. Good. {change} NAMED in {HERE}, so that it stays this way."
        ));
    }
    if count == known {
        return None;
    }
    let places: Vec<_> = found
        .iter()
        .map(|(n, name)| format!("{n} ({name})"))
        .collect();
    let places = places.join(", ");
    let before = match known {
        0 => String::new(),
        _ => format!(" Known so far: {known}. Now: {count}."),
    };
    let repair = if file.starts_with(KERNEL) {
        "The rules of the kernel are the same for all tools. Let the caller in crates/pefleet find out what depends on the tool, and pass in the answer."
    } else {
        "Only the driver of a tool in drivers/ knows its name, so that another tool needs no change here. Put what depends on the tool behind a trait in drivers/mod.rs, such as `Terminal`, and ask that. A new driver needs its `pub mod` in drivers/mod.rs, of course."
    };
    Some(format!(
        "{file} names a tool in line {places}.{before} {repair} If the name has to be here, set the number of this file to {count} in NAMED in {HERE}."
    ))
}

/// The lines with one of the [`NAMES`], and which one it is. A line counts once.
fn lines_with_names(text: &str) -> Vec<(usize, &'static str)> {
    let has = |line: &str, name: &str| {
        line.match_indices(name).any(|(at, _)| {
            let letter = |c: Option<char>| c.is_some_and(char::is_alphabetic);
            let before = line[..at].chars().next_back();
            let after = line[at + name.len()..].chars().next();
            name != "rex" || !letter(before) && !letter(after)
        })
    };
    let lines = text.lines().zip(1..).filter_map(|(line, n)| {
        let line = line.to_ascii_lowercase();
        Some((n, *NAMES.iter().find(|name| has(&line, name))?))
    });
    lines.collect()
}

/// The text without comments and without the tests in it. The lines keep their numbers. This relies on the
/// format that `cargo fmt` makes.
fn code(text: &str) -> String {
    let mut code = String::new();
    let mut lines = text.lines().peekable();
    let mut in_tests = false;
    while let Some(line) = lines.next() {
        in_tests |=
            line == "#[cfg(test)]" && lines.peek().is_some_and(|next| next.starts_with("mod "));
        if !in_tests {
            code += without_comment(line);
        }
        in_tests &= line != "}";
        code.push('\n');
    }
    code
}

fn without_comment(line: &str) -> &str {
    if line.trim_start().starts_with("//") {
        return "";
    }
    let in_text = |before: &str| before.replace("\\\"", "").matches('"').count() % 2 == 1;
    let mut comments = line.match_indices(" //").map(|(at, _)| at);
    let comment = comments.find(|at| !in_text(&line[..*at]));
    &line[..comment.unwrap_or(line.len())]
}

/// Everything of this crate that a module mentions, as a path from the top of the crate, with its line
fn paths_from_the_top<'a>(module: &[&'a str], text: &'a str) -> Vec<(usize, Vec<&'a str>)> {
    let mut all = paths(text, "crate");
    // After `use crate::drivers`, the path of a driver begins with this.
    for (line, path) in paths(text, "drivers") {
        all.push((line, [&["drivers"], &path[..]].concat()));
    }
    let module = match module {
        [directory @ .., "mod"] => directory,
        _ => module,
    };
    for (line, path) in paths(text, "super") {
        let more = path.iter().take_while(|part| **part == "super").count();
        let up = module.len().saturating_sub(1 + more);
        all.push((line, [&module[..up], &path[more..]].concat()));
    }
    all
}

/// What follows `start::` in each place, with its line. `a::{b, c::d}` is two paths.
fn paths<'a>(text: &'a str, start: &str) -> Vec<(usize, Vec<&'a str>)> {
    let start = format!("{start}::");
    let mut found = Vec::new();
    for (at, _) in text.match_indices(&start) {
        let before = text[..at].chars().next_back();
        if !before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == ':') {
            branches(text, at + start.len(), &[], &mut found);
        }
    }
    let line = |at: usize| text[..at].matches('\n').count() + 1;
    found
        .into_iter()
        .map(|(at, path)| (line(at), path))
        .collect()
}

/// Read the rest of a path from `at`, and give back where it ends.
fn branches<'a>(
    text: &'a str,
    at: usize,
    path: &[&'a str],
    found: &mut Vec<(usize, Vec<&'a str>)>,
) -> usize {
    let at = text.len() - text[at..].trim_start().len();
    let rest = &text[at..];
    if rest.starts_with('{') {
        let mut at = at + 1;
        loop {
            at = branches(text, at, path, found);
            // Over `as name`
            let Some(end) = text[at..].find([',', '}']) else {
                return text.len();
            };
            at += end + 1;
            if text[..at].ends_with('}') {
                return at;
            }
        }
    }
    let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_');
    let word = &rest[..end.unwrap_or(rest.len())];
    let mut path = path.to_vec();
    path.extend(Some(word).filter(|word| !["", "self"].contains(word)));
    let end = at + word.len();
    if !word.is_empty() && text[end..].starts_with("::") {
        return branches(text, end + 2, &path, found);
    }
    found.push((at, path));
    end
}

/// What [`check`] says about one file, if nothing is known to be wrong
fn told(file: &str, text: &str) -> Vec<String> {
    check(&[(file.into(), text.into())], &[], &[])
}

/// There is exactly one problem, and it has all these words.
#[track_caller]
fn assert_told(problems: &[String], words: &[&str]) {
    let [problem] = problems else {
        panic!("not one problem: {problems:#?}");
    };
    for word in words {
        assert!(problem.contains(word), "no {word:?} in: {problem}");
    }
}

#[test]
fn a_new_module_needs_a_place() {
    let told_of = |file| told(file, "fn main() {}");
    assert_told(
        &told_of("crates/pefleet/src/board.rs"),
        &["src/board.rs", "`board`", "LAYERS"],
    );
    assert_told(
        &told_of("crates/pefleet/src/drivers/zellij.rs"),
        &["drivers/zellij.rs", "`zellij`", "DRIVERS", "HELPERS"],
    );
    let nothing: [String; 0] = [];
    assert_eq!(told_of("crates/pefleet/src/wait.rs"), nothing);
    assert_eq!(told_of("crates/pefleet/src/lib.rs"), nothing);
    assert_eq!(
        told_of("crates/pefleet/src/drivers/claude/more.rs"),
        nothing
    );
}

#[test]
fn a_module_does_not_use_what_is_further_out() {
    let file = "crates/pefleet/src/facts.rs";
    let words = ["src/facts.rs:2", "`rounds`", "`facts`", "further out"];
    for text in [
        "\nuse crate::rounds::Round;",
        "\nuse crate::{files, rounds as r, store};",
        "use crate::{\n    rounds::{self, Round}, store::{Locked, Store},\n};",
        "\nuse super::rounds;",
        "\nfn f() { crate::rounds::once() }",
    ] {
        assert_told(&told(file, text), &words);
    }
    let driver = "crates/pefleet/src/drivers/claude/more.rs";
    let words = ["more.rs:1", "`settings`", "`drivers`"];
    assert_told(&told(driver, "use super::super::super::settings;"), &words);
    for fine in [
        "use crate::{checks, settings::Settings, store};",
        "// See crate::rounds.",
        "fn f() {} // like crate::rounds",
        "#[cfg(test)]\nmod tests {\n    use crate::rounds;\n}",
    ] {
        assert!(told(file, fine).is_empty(), "{fine}");
    }
    let after_the_tests = "#[cfg(test)]\nmod tests {\n}\nuse crate::rounds;";
    assert_told(&told(file, after_the_tests), &["src/facts.rs:4"]);
}

#[test]
fn only_the_settings_pick_a_driver() {
    let words = ["src/facts.rs:1", "`drivers::worktree`", "Settings", "trait"];
    let file = "crates/pefleet/src/facts.rs";
    for text in [
        "use crate::drivers::worktree::Worktrees;",
        "use crate::drivers::{Level, worktree};",
        "fn f() { drivers::worktree::remove() }",
    ] {
        assert_told(&told(file, text), &words);
    }
    let text = "use crate::drivers::worktree::Worktrees;";
    assert!(told("crates/pefleet/src/settings.rs", text).is_empty());
    assert!(told("crates/pefleet/src/drivers/delivery.rs", text).is_empty());
    assert!(told(file, "use crate::drivers::{Level, git::Repo};").is_empty());
}

#[test]
fn only_a_driver_knows_the_name_of_its_tool() {
    let file = "crates/pefleet/src/launch.rs";
    let text = "let a = \"Herdr\"; // and rex\nlet regex = 1;\nlet rex_delay = \"https://a\";\n";
    let words = [
        "src/launch.rs",
        "line 1 (herdr), 3 (rex)",
        "`Terminal`",
        "to 2 in",
    ];
    assert_told(&told(file, text), &words);
    assert!(told("crates/pefleet/src/drivers/herdr.rs", text).is_empty());

    let files = [(file.to_string(), text.to_string())];
    let with = |known| check(&files, &[(file, known)], &[]);
    assert_told(&with(1), &["Known so far: 1. Now: 2."]);
    assert!(with(2).is_empty());
    assert_told(&with(3), &["fewer", "Lower its number to 2"]);
    assert_told(
        &check(&[], &[(file, 1)], &[]),
        &["fewer", "Remove its line"],
    );
}

#[test]
fn the_kernel_does_no_input_or_output_and_knows_no_tool() {
    let file = "crates/pefleet-kernel/src/decide/round.rs";
    let words = ["decide/round.rs:1", "std::fs", "kernel"];
    assert_told(&told(file, "use std::fs::File;"), &words);
    assert_told(&told(file, "use std::{collections::BTreeMap, fs};"), &words);
    assert_told(&told(file, "fn f() { std::fs::read(\"a\") }"), &words);
    assert_told(
        &told(file, "let a = \"tmux\";"),
        &["line 1 (tmux)", "kernel"],
    );
    assert!(told(file, "use std::collections::BTreeMap;").is_empty());
}

#[test]
fn an_exception_ends_when_nobody_needs_it() {
    let exceptions = [("facts", "rounds", "a reason")];
    let with = |text: &str| {
        let file = "crates/pefleet/src/facts.rs";
        check(&[(file.into(), text.into())], &[], &exceptions)
    };
    assert!(with("use crate::rounds;").is_empty());
    assert_told(&with(""), &["`facts`", "`rounds`", "EXCEPTIONS"]);
}
