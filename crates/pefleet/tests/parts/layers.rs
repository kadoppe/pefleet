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
//! - Nothing in `drivers/` reads the environment. What a driver needs of it comes from the caller.
//! - Modules do not use each other in a circle, also not within a row.
//! - The [`FILES_OF_EXTENSIONS`] are between the requests and the extensions. Neither the kernel nor `crates/pefleet`
//!   names one.
//! - `crates/pefleet-extensions` is outside of all this, like an extension that somebody else has written. It and the other
//!   two crates do not know each other. In there, one module reads the environment, one starts programs, and only the
//!   extensions about GitHub know GitHub.
//!
//! When this fails, the message says what to do. The program does not follow these rules everywhere yet.
//! [`NAMED`], [`EXCEPTIONS`], [`ENVIRONMENT`] and [`CIRCLES`] have what is left, and are there to become shorter. If
//! your change really needs a larger number or another exception, put it there, and a review will see it.
//!
//! `docs/ARCHITECTURE.md` says what each module is about and where something new goes.
//!
//! This follows paths such as `crate::chain`, and no calls of methods. `impl Engine` is spread over several modules, so
//! one can call into another with `self.launch()` unseen, and some circles are only there.
//!
//! This cannot see what a thing means, for example that one answer stands for two different facts. A review has
//! to look for that.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::Path;

/// The modules of `crates/pefleet/src`, innermost first. `lib.rs` and `main.rs` are in no row and are not read.
/// A row may have a module that does not exist yet.
const LAYERS: &[&[&str]] = &[
    // Base: needs nothing else of pefleet
    &[
        "asleep", "flock", "history", "scratch", "screen", "shown", "stop", "store", "values",
    ],
    // Drivers: carry out what they are told. What they need to know comes from the caller
    &["drivers"],
    // Setting: where the state is and what the person has set. Picks the drivers
    &[
        "cards",
        "conf",
        "files",
        "pipelines",
        "place",
        "policy",
        "project",
        "queues",
        "sandbox",
        "settings",
    ],
    // Facts: find out what the kernel asks for, without judging it
    &["beside", "checks", "extension", "facts", "request", "space"],
    // Orchestrator: carries out the decisions of the kernel
    &[
        "actions",
        "card_check",
        "chain",
        "conditions",
        "daemon",
        "engine",
        "external",
        "follow",
        "issue_check",
        "launch",
        "monitor",
        "own",
        "preview",
        "queue_check",
        "reviews",
        "rounds",
        "setup",
        "tidy",
        "tokens",
        "tracker",
        "verdicts",
    ],
    // Commands: what a person types and reads. First what other commands may use
    &[
        "inbox", "insights", "list", "opened", "options", "recap", "state", "times", "wait",
    ],
    &[
        "adopt",
        "allow",
        "answer",
        "ask",
        "author",
        "card",
        "change",
        "doctor",
        "focus",
        "issues",
        "orchestrate",
        "sent",
        "inbox_view",
    ],
    // What opens a review sends its comments, as an answer does
    &["review"],
    &["commands"],
];

/// Modules that may use less than their row says: the module, and all that it may use of pefleet.
const ONLY: &[(&str, &[&str])] = &[
    // It shows an object that anybody can read. What a view needs has to be in there, so that others can build one too
    ("inbox_view", &["screen"]),
];

/// The files in `drivers/` that know one tool each. A directory with the same name belongs to the file.
const DRIVERS: &[&str] = &[
    "claude", "codex", "desktop", "disk", "github", "herdr", "merges", "orca", "pehq", "reports",
    "rex", "tmux", "unknown", "worktree",
];

/// The other files in `drivers/`. Everybody may use these. But only `settings.rs` builds a terminal from what
/// `terminals` has, so that tests can put another one in its place.
const HELPERS: &[&str] = &[
    "delivery",
    "exchange",
    "git",
    "include",
    "leftovers",
    "mod",
    "processes",
    "program",
    "records",
    "terminals",
];

/// The names that only a driver may contain, in any case. `rex` counts only as a word
/// of its own, also in `RexWindow`, because others contain these letters: `OsStrExt`.
const NAMES: &[&str] = &[
    "claude",
    "codex",
    "herdr",
    "orca",
    "osascript",
    "rex",
    "tmux",
];

/// Files in the state of a goal whose form only requests and extensions know, so that a project can replace both. If
/// a new extension that comes with pefleet has such a file, put it here.
const FILES_OF_EXTENSIONS: &[&str] = &[
    "prs.json",
    "segments.json",
    "pr-comments.json",
    "pr-comments.md",
    "pr-decided.json",
    "pr-proposals.json",
    "pr-done.json",
    "reviewing.json",
];

/// What the kernel must not use of `std`. `path` is not here, because comparing paths is fine. `Path::exists`
/// and the like look at the disk, and `clippy.toml` of the kernel has those.
const OUTSIDE: &[&str] = &["env", "fs", "io", "net", "process", "thread", "time"];

/// What reads the environment, of `std::env`. The last two look at `TMPDIR` and `HOME`.
const READING: &[&str] = &["var", "var_os", "vars", "vars_os", "temp_dir", "home_dir"];

/// Macros that print, so the kernel must not use them either
const PRINTING: &[&str] = &["dbg!", "eprint!", "eprintln!", "print!", "println!"];

/// How many lines outside of the drivers have one of the [`NAMES`]. All other files have none.
const NAMED: &[(&str, usize)] = &[
    ("crates/pefleet/src/drivers/mod.rs", 6), // one `pub mod` for each driver
    ("crates/pefleet/src/drivers/terminals.rs", 4), // one line for each terminal
    ("crates/pefleet/src/settings.rs", 41),   // also the settings and the choice of the agents
    ("crates/pefleet-extensions/src/changes.rs", 1), // a file in which agents look for instructions
    ("crates/pefleet-extensions/src/github/ask_again.rs", 2), // `authorCanPushToRepository` of GitHub
];

/// Who uses something against the rules: the module, what it uses, and why that is so
const EXCEPTIONS: &[(&str, &str, &str)] = &[];

/// Which drivers read the environment all the same: the file, the variable, and why that is so. The name of the variable
/// has to be in the line that reads it.
const ENVIRONMENT: &[(&str, &str, &str)] = &[(
    "crates/pefleet/src/drivers/program.rs",
    "PATH",
    "a program is looked up where the system would look, unless the caller gives it another PATH",
)];

/// The circles that there are: which module uses which. Each pair is a part of one. A pair and not a whole group,
/// because one more pair within a group is one more circle.
const CIRCLES: &[(&str, &str)] = &[
    ("chain", "setup"),
    ("setup", "chain"),
    ("setup", "tidy"),
    ("tidy", "chain"),
    ("tidy", "setup"),
    ("files", "settings"),
    ("place", "settings"),
    ("settings", "files"),
    ("settings", "place"),
    ("place", "sandbox"),
    ("queues", "place"),
    ("queues", "sandbox"),
    ("queues", "settings"),
    ("sandbox", "queues"),
    ("sandbox", "settings"),
    ("settings", "queues"),
    ("settings", "sandbox"),
];

const HERE: &str = file!();
const PROGRAM: &str = "crates/pefleet/src/";
const KERNEL: &str = "crates/pefleet-kernel/src/";
const EXTENSIONS: &str = "crates/pefleet-extensions/src/";

/// Which crate of ours depends on which. There is nothing else.
const DEPENDS: &[(&str, &str)] = &[("pefleet", "pefleet-kernel")];

/// What may use `github` in `crates/pefleet-extensions/src`, besides the files in `github/`. A module may be here that does not
/// exist yet.
const ABOUT_GITHUB: &[&str] = &["follow.rs", "follow/reviews.rs", "main.rs", "tracker.rs"];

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
    let mut problems = check(&files, NAMED, EXCEPTIONS);
    problems.extend(check_environment(&files, ENVIRONMENT));
    problems.extend(check_circles(&files, CIRCLES));
    problems.extend(check_extensions(&files));
    problems.extend(check_crates(&manifests(&root)));
    assert!(
        problems.is_empty(),
        "The source breaks the rules about layers. The top of {HERE} explains them.\n\n{}\n",
        problems.join("\n\n")
    );
}

#[test]
fn only_the_add_command_builds_the_add_event() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect(&src, &src, &mut files);
    let mut sites = Vec::new();
    for (file, source) in files {
        for _ in code(&source).matches("Event::Add {") {
            sites.push(file.clone());
        }
    }
    assert_eq!(sites, ["commands/add.rs"]);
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

/// The `Cargo.toml` of each crate, with its path from the top of the repository
fn manifests(root: &Path) -> Vec<(String, String)> {
    let mut all = Vec::new();
    for entry in fs::read_dir(root.join("crates")).unwrap() {
        let path = entry.unwrap().path().join("Cargo.toml");
        if let Ok(text) = fs::read_to_string(&path) {
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            all.push((name.into(), text));
        }
    }
    all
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
        // An extension may know them.
        if !file.starts_with(EXTENSIONS) {
            check_files(file, &text, &mut problems);
        }
        if let Some(inside) = file.strip_prefix(PROGRAM) {
            if ["lib.rs", "main.rs"].contains(&inside) {
                continue;
            }
            let module: Vec<&str> = inside.trim_end_matches(".rs").split('/').collect();
            check_place(file, &module, &mut problems);
            check_uses(file, &module, &text, exceptions, &mut needed, &mut problems);
            check_only(file, &module, &text, &mut problems);
            if module[0] == "drivers" && module.get(1).is_some_and(|name| DRIVERS.contains(name)) {
                continue;
            }
        } else if file.starts_with(KERNEL) {
            check_kernel(file, &text, &mut problems);
        }
        check_exports(file, &text, &mut problems);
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

/// Does everything in `drivers/` get the environment from the caller?
fn check_environment(files: &[(String, String)], known: &[(&str, &str, &str)]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut needed = BTreeSet::new();
    for (file, text) in files {
        let inside = file.strip_prefix(PROGRAM).unwrap_or_default();
        if !inside.starts_with("drivers/") {
            continue;
        }
        let text = code(text);
        for (line, what) in uses_of_std(&text, "env", READING) {
            let words = text.lines().nth(line - 1).unwrap_or_default();
            let names = |variable: &str| words.contains(&format!("\"{variable}\""));
            let place = known.iter().find(|(f, v, _)| f == file && names(v));
            if let Some((file, variable, _)) = place {
                needed.insert((*file, *variable));
                continue;
            }
            problems.push(format!(
                "{file}:{line} uses `env::{what}`. A driver does not read the environment by itself, so that a test or another caller can give it another one. Let the caller pass it in, as `Needs` in drivers/terminals.rs does for a terminal. If this has to wait, add it to ENVIRONMENT in {HERE}, with the reason, and write the name of the variable into this line as a text."
            ));
        }
    }
    for (file, variable, _) in known {
        if !needed.contains(&(*file, *variable)) {
            problems.push(format!(
                "{file} does not read `{variable}` from the environment any more. Good. Remove that entry from ENVIRONMENT in {HERE}, so that it stays this way."
            ));
        }
    }
    problems
}

/// Where a text uses one of these of a module of `std`, however it gets there
fn uses_of_std<'a>(text: &'a str, module: &str, these: &[&str]) -> BTreeSet<(usize, &'a str)> {
    let mut found = paths(text, module);
    for (line, path) in paths(text, "std") {
        if path.first() == Some(&module) {
            found.push((line, path[1..].to_vec()));
        }
    }
    let used = found.iter().filter_map(|(line, path)| {
        let what = path.first().filter(|what| these.contains(what))?;
        Some((*line, *what))
    });
    used.collect()
}

/// Does each module of the extensions do only what is its own?
fn check_extensions(files: &[(String, String)]) -> Vec<String> {
    let mut problems = Vec::new();
    for (file, text) in files {
        let Some(inside) = file.strip_prefix(EXTENSIONS) else {
            continue;
        };
        let text = code(text);
        if inside != "world.rs" {
            for (line, what) in uses_of_std(&text, "env", READING) {
                problems.push(format!(
                    "{file}:{line} uses `env::{what}`. In this crate, only world.rs reads the environment, so that one place knows what pefleet promises and which settings there are. Ask the `World` for it."
                ));
            }
        }
        if inside != "run.rs" {
            for (line, what) in uses_of_std(&text, "process", &["Command"]) {
                problems.push(format!(
                    "{file}:{line} uses `process::{what}`. In this crate, only run.rs starts programs, so that all of them end with this one. Use a function in there."
                ));
            }
        }
        if inside.starts_with("github/") || ABOUT_GITHUB.contains(&inside) {
            continue;
        }
        let module: Vec<&str> = inside.trim_end_matches(".rs").split('/').collect();
        let used = paths_from_the_top(&module, &text).into_iter();
        let lines = used.filter(|(_, path)| path.first() == Some(&"github"));
        for line in lines.map(|(line, _)| line).collect::<BTreeSet<_>>() {
            problems.push(format!(
                "{file}:{line} uses `github`. An extension that is not about GitHub must work without it. Move what both need into a module of its own. If this one is about GitHub, put it into github/, or add it to ABOUT_GITHUB in {HERE}."
            ));
        }
    }
    problems
}

/// Do the crates depend on each other only where that is known?
fn check_crates(manifests: &[(String, String)]) -> Vec<String> {
    let name = |file: &str| file.split('/').nth(1).unwrap_or_default().to_owned();
    let ours: Vec<String> = manifests.iter().map(|(file, _)| name(file)).collect();
    let mut problems = Vec::new();
    for (file, text) in manifests {
        let from = name(file);
        // In a table such as `[dev-dependencies]` or `[dependencies.serde]`, with that line itself
        let mut in_table = false;
        for (line, n) in text.lines().zip(1..) {
            if line.starts_with('[') {
                in_table = line.contains("dependencies");
            }
            if !in_table {
                continue;
            }
            // The name of a crate is also in a path, or in `package = "..."`.
            let is_part = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
            let line = line.split('#').next().unwrap_or_default();
            let mut words = line.split(|c| !is_part(c));
            let other = words.find(|word| *word != from && ours.iter().any(|one| one == word));
            if let Some(to) = other
                && !DEPENDS.contains(&(&from, to))
            {
                problems.push(format!(
                    "{file}:{n} names `{to}`. `{from}` must not depend on it: pefleet and the extensions meet only as programs, through variables, text and exit codes, and the kernel knows neither. DEPENDS in {HERE} has what is allowed."
                ));
            }
        }
    }
    problems
}

/// Are there no circles but the known ones? A directory such as `drivers/` counts as one module.
fn check_circles(files: &[(String, String)], known: &[(&str, &str)]) -> Vec<String> {
    // Which module uses which, and the first place where it does
    let mut uses = BTreeMap::<(String, String), String>::new();
    for (file, text) in files {
        let Some(inside) = file.strip_prefix(PROGRAM) else {
            continue;
        };
        let module: Vec<&str> = inside.trim_end_matches(".rs").split('/').collect();
        let from = module[0];
        for (line, path) in paths_from_the_top(&module, &code(text)) {
            let to = path.first().filter(|to| **to != from && row(to).is_some());
            if let (Some(to), Some(_)) = (to, row(from)) {
                let place = uses.entry((from.into(), to.to_string()));
                place.or_insert_with(|| format!("{file}:{line}"));
            }
        }
    }
    let mut problems = Vec::new();
    let mut needed = BTreeSet::new();
    for ((from, to), place) in &uses {
        let Some(back) = way(&uses, to, from) else {
            continue;
        };
        let pair = (from.as_str(), to.as_str());
        if known.contains(&pair) {
            needed.insert(pair);
            continue;
        }
        let circle = back.join("` uses `");
        problems.push(format!(
            "{place} uses `{to}`, which closes a circle: `{from}` uses `{circle}`. None of them can be understood or tested alone then. Each pair that is not in CIRCLES yet is listed, and `git diff` shows which of them is new. Move what both need into a module that is further in and about that subject, or let the caller pass it in. If this has to wait, add the pair to CIRCLES in {HERE}."
        ));
    }
    for (from, to) in known {
        if !needed.contains(&(*from, *to)) {
            problems.push(format!(
                "That `{from}` uses `{to}` is not a part of a circle any more. Good. Remove that pair from CIRCLES in {HERE}, so that it stays this way."
            ));
        }
    }
    problems
}

/// The shortest way from one module to another, with both of them, along what they use
fn way<'a>(
    uses: &'a BTreeMap<(String, String), String>,
    from: &'a str,
    to: &str,
) -> Option<Vec<&'a str>> {
    let mut ways = VecDeque::from([vec![from]]);
    let mut seen = BTreeSet::from([from]);
    while let Some(way) = ways.pop_front() {
        let last = *way.last()?;
        if last == to {
            return Some(way);
        }
        for (_, next) in uses.keys().filter(|(user, _)| user == last) {
            if seen.insert(next) {
                ways.push_back([&way[..], &[next]].concat());
            }
        }
    }
    None
}

/// Does the file leave those of the extensions alone?
fn check_files(file: &str, text: &str, problems: &mut Vec<String>) {
    for (line, n) in text.lines().zip(1..) {
        for name in FILES_OF_EXTENSIONS {
            if line.contains(name) {
                problems.push(format!(
                    "{file}:{n} names `{name}`. In these two crates, nothing knows this file, only requests and extensions do, so that a project can have others in their place. Use what the queue knows, or let an extension read the file and answer."
                ));
            }
        }
    }
}

/// Does this part of the kernel only decide?
fn check_kernel(file: &str, text: &str, problems: &mut Vec<String>) {
    let mut found = BTreeSet::new();
    for (line, path) in paths(text, "std") {
        let part = path.first().filter(|part| OUTSIDE.contains(part));
        found.extend(part.map(|part| (line, format!("std::{part}"))));
    }
    for (line, n) in text.lines().zip(1..) {
        let mut words = line.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '!');
        let printing = words.find(|word| PRINTING.contains(word));
        found.extend(printing.map(|word| (n, word.into())));
    }
    for (line, what) in found {
        problems.push(format!(
            "{file}:{line} uses {what}. The kernel only decides: the same input always gives the same answer, and nothing else happens. Let the caller in crates/pefleet look it up and pass it in with the event, or return an effect that says what to do."
        ));
    }
}

/// Does the file give a driver another path? Then nobody would see who uses it.
fn check_exports(file: &str, text: &str, problems: &mut Vec<String>) {
    let mut at = 0;
    for (line, n) in text.split_inclusive('\n').zip(1..) {
        let mut found = Vec::new();
        if line.trim_start().starts_with("pub")
            && let Some(begin) = line.find(" use ")
        {
            branches(text, at + begin + " use ".len(), None, &[], &mut found);
        }
        let mut words = found.iter().flat_map(|(_, path)| path);
        if let Some(driver) = words.find(|word| DRIVERS.contains(word)) {
            problems.push(format!(
                "{file}:{n} makes something of the driver `{driver}` public under another path, so that this test cannot see who uses it. Let settings.rs create it, and let all others use it through its trait in drivers/mod.rs."
            ));
        }
        at += line.len();
    }
}

/// Is the module in a row?
fn check_place(file: &str, module: &[&str], problems: &mut Vec<String>) {
    let name = module[0];
    if row(name).is_none() {
        problems.push(format!(
            "{file}: nobody has said yet what the module `{name}` may use. Add it to LAYERS in {HERE}: in the same row as the modules that it uses or further down, and in the same row as those that use it or further up."
        ));
    }
    let driver = module.get(1).copied().unwrap_or("mod");
    if name == "drivers" && !DRIVERS.contains(&driver) && !HELPERS.contains(&driver) {
        let name = driver;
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
    let mut found = BTreeMap::<String, BTreeSet<usize>>::new();
    for (line, path) in paths_from_the_top(module, text) {
        let Some(to) = path.first() else { continue };
        if let (Some(mine), Some(other)) = (row(from), row(to))
            && other > mine
        {
            found.entry(to.to_string()).or_default().insert(line);
        }
        if let ["drivers", driver, ..] = path[..]
            && DRIVERS.contains(&driver)
            && !["drivers", "settings"].contains(&from)
        {
            found
                .entry(format!("drivers::{driver}"))
                .or_default()
                .insert(line);
        }
    }
    for (to, lines) in found {
        let lines: Vec<_> = lines.iter().map(usize::to_string).collect();
        let line = &lines[0];
        let also = match lines.len() {
            1 => String::new(),
            _ => format!(" (also in line {})", lines[1..].join(", ")),
        };
        let exception = exceptions.iter().find(|(a, b, _)| *a == from && *b == to);
        if let Some((from, to, _)) = exception {
            needed.insert((from, to));
        } else if to.starts_with("drivers::") {
            problems.push(format!(
                "{file}:{line} uses `{to}`{also}. Only settings.rs picks a driver, so that all others work with any of them. Get it from `Settings`, and use it through its trait in drivers/mod.rs. If the trait cannot do what you need, extend the trait. If this has to wait, add it to EXCEPTIONS in {HERE}, with the reason."
            ));
        } else {
            problems.push(format!(
                "{file}:{line} uses `{to}`{also}, but `{to}` is further out than `{from}`: it may use `{from}`, and not the other way round. Move what both need into a module that is further in and about that subject, or let the caller pass it in. If this has to wait, add it to EXCEPTIONS in {HERE}, with the reason."
            ));
        }
    }
}

/// Does a module that is in [`ONLY`] use nothing else of pefleet?
fn check_only(file: &str, module: &[&str], text: &str, problems: &mut Vec<String>) {
    let Some((name, only)) = ONLY.iter().find(|(name, _)| *name == module[0]) else {
        return;
    };
    let mut found = BTreeSet::new();
    for (line, path) in paths_from_the_top(module, text) {
        let part = path.first().filter(|part| *part != name);
        found.extend(part.filter(|part| !only.contains(part)).map(|p| (line, *p)));
    }
    let kernel = paths(text, "pefleet_kernel");
    found.extend(kernel.iter().map(|(line, _)| (*line, "pefleet_kernel")));
    for (line, what) in found {
        let only = only.join("` and `");
        problems.push(format!(
            "{file}:{line} uses `{what}`, but `{name}` may only use `{only}` of pefleet. It shows what is in the object, so put what it needs there, or let the caller pass it in."
        ));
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
        _ => format!(" Known so far: {known}. Now: {count}, and `git diff` shows which are new."),
    };
    let repair = if file.starts_with(KERNEL) {
        "The rules of the kernel are the same for all tools. Let the caller in crates/pefleet find out what depends on the tool, and pass in the answer."
    } else if file.strip_prefix(PROGRAM) == Some("settings.rs") {
        "This file picks the drivers, and reads the settings of those that are no terminals. Anything else about a tool belongs in its driver. For a terminal, that is its `KIND`."
    } else if file.strip_prefix(PROGRAM) == Some("drivers/mod.rs") {
        "This file has the traits, which are the same for all tools, and one `pub mod` for each driver. Anything else about a tool belongs in its driver."
    } else if file.strip_prefix(PROGRAM) == Some("drivers/terminals.rs") {
        "This file has one line for each terminal. Anything else about one belongs in the `KIND` in its driver."
    } else {
        "Only the driver of a tool in drivers/ knows its name, so that another tool needs no change here. Put what depends on the tool behind a trait in drivers/mod.rs, such as `Terminal`, and ask that."
    };
    Some(format!(
        "{file} names a tool in line {places}.{before} {repair} If the name has to be here, set the number of this file to {count} in NAMED in {HERE}."
    ))
}

/// The lines with one of the [`NAMES`], and which one it is. A line counts once.
fn lines_with_names(text: &str) -> Vec<(usize, &'static str)> {
    // Does a word end between these two?
    let apart = |a: Option<char>, b: Option<char>| match (a, b) {
        (Some(a), Some(b)) if a.is_alphabetic() && b.is_alphabetic() => {
            a.is_lowercase() && b.is_uppercase()
        }
        _ => true,
    };
    let has = |line: &str, name: &str| {
        let lower = line.to_ascii_lowercase();
        lower.match_indices(name).any(|(at, _)| {
            let (before, rest) = line.split_at(at);
            let (word, after) = rest.split_at(name.len());
            name != "rex"
                || apart(before.chars().next_back(), word.chars().next())
                    && apart(word.chars().next_back(), after.chars().next())
        })
    };
    let lines = text
        .lines()
        .zip(1..)
        .filter_map(|(line, n)| Some((n, *NAMES.iter().find(|name| has(line, name))?)));
    lines.collect()
}

/// The text without comments and without the tests in it. The lines keep their numbers. This relies on the
/// format that `cargo fmt` makes.
fn code(text: &str) -> String {
    let mut code = String::new();
    let mut lines = text.lines().peekable();
    let mut in_tests = false;
    while let Some(line) = lines.next() {
        in_tests |= line == "#[cfg(test)]"
            && lines
                .peek()
                .is_some_and(|next| next.starts_with("mod ") && next.ends_with('{'));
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
    let in_text = |before: &str| {
        // Quotes that begin or end no text
        let before = before
            .replace(r"\\", "")
            .replace("\\\"", "")
            .replace("'\"'", "");
        before.matches('"').count() % 2 == 1
    };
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
            branches(text, at + start.len(), None, &[], &mut found);
        }
    }
    let line = |at: usize| text[..at].matches('\n').count() + 1;
    found
        .into_iter()
        .map(|(at, path)| (line(at), path))
        .collect()
}

/// Read the rest of a path from `at`, and give back where it ends. `first` is the place of its first word.
fn branches<'a>(
    text: &'a str,
    at: usize,
    first: Option<usize>,
    path: &[&'a str],
    found: &mut Vec<(usize, Vec<&'a str>)>,
) -> usize {
    let at = text.len() - text[at..].trim_start().len();
    let rest = &text[at..];
    if rest.starts_with('{') {
        let mut at = at + 1;
        loop {
            at = branches(text, at, first, path, found);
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
    let first = first.unwrap_or(at);
    let mut path = path.to_vec();
    path.extend(Some(word).filter(|word| !["", "self"].contains(word)));
    let end = at + word.len();
    if !word.is_empty() && text[end..].starts_with("::") {
        return branches(text, end + 2, Some(first), &path, found);
    }
    found.push((first, path));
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
    assert_eq!(told_of("crates/pefleet/src/drivers.rs"), nothing);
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
        "\nuse crate::{self, rounds};",
        "\nuse super::rounds;",
        "\nfn f() { crate::rounds::once() }",
    ] {
        assert_told(&told(file, text), &words);
    }
    let driver = "crates/pefleet/src/drivers/claude/more.rs";
    let words = [":1", "`settings`", "`drivers`"];
    assert_told(&told(driver, "use super::super::super::settings;"), &words);
    let traits = "crates/pefleet/src/drivers/mod.rs";
    assert_told(&told(traits, "use super::settings;"), &words);
    let twice = "use crate::rounds::{\n    Round, once,\n};\nuse crate::rounds;";
    assert_told(&told(file, twice), &["facts.rs:1", "(also in line 4)"]);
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
    let in_another_file = "#[cfg(test)]\nmod tests;\nuse crate::rounds;";
    assert_told(&told(file, in_another_file), &["src/facts.rs:3"]);
}

#[test]
fn the_view_knows_only_the_object_and_the_screen() {
    let file = "crates/pefleet/src/inbox_view/inbox.rs";
    for (text, what) in [
        ("\nuse crate::engine::now;", "`engine`"),
        ("\nuse crate::{screen::Grid, store::Store};", "`store`"),
        ("\nuse super::super::settings;", "`settings`"),
        ("\nuse crate::state::Watcher;", "`state`"),
        ("\nuse pefleet_kernel::Queue;", "`pefleet_kernel`"),
    ] {
        assert_told(
            &told(file, text),
            &["inbox_view/inbox.rs:2", what, "only use `screen`"],
        );
    }
    let fine = "use super::object::text;\nuse crate::{screen::Grid, inbox_view::full};";
    assert!(told(file, fine).is_empty());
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
    assert!(told(file, "use my_drivers::worktree;").is_empty());
    let export = "mod a;\npub use worktree::{\n    PlainDirectory,\n};";
    let words = ["drivers/mod.rs:2", "`worktree`", "another path"];
    assert_told(&told("crates/pefleet/src/drivers/mod.rs", export), &words);
    let export = "pub(crate) use crate::drivers::worktree::PlainDirectory;";
    let words = ["settings.rs:1", "`worktree`", "another path"];
    assert_told(&told("crates/pefleet/src/settings.rs", export), &words);
}

#[test]
fn only_a_driver_knows_the_name_of_its_tool() {
    let file = "crates/pefleet/src/launch.rs";
    let text = "let a = \"Herdr\"; // and rex\nuse a::OsStrExt;\nlet rex_delay = 1;\n";
    let words = [
        "src/launch.rs",
        "line 1 (herdr), 3 (rex)",
        "`Terminal`",
        "to 2 in",
    ];
    assert_told(&told(file, text), &words);
    assert!(told("crates/pefleet/src/drivers/herdr.rs", text).is_empty());
    for named in ["struct RexWindow;", r#""see // \" // rex""#, "PEFLEET_REX"] {
        assert_told(&told(file, named), &["line 1 (rex)"]);
    }
    for fine in ["a.trex()", "b.rext()", "'\"' // rex", r#""\\" // rex"#] {
        assert!(told(file, fine).is_empty(), "{fine}");
    }
    let settings = "crates/pefleet/src/settings.rs";
    assert_told(&told(settings, text), &["picks the drivers", "to 2 in"]);

    let files = [(file.to_string(), text.to_string())];
    let with = |known| check(&files, &[(file, known)], &[]);
    assert_told(&with(1), &["Known so far: 1. Now: 2,"]);
    assert!(with(2).is_empty());
    assert_told(&with(3), &["fewer", "Lower its number to 2"]);
    assert_told(
        &check(&[], &[(file, 1)], &[]),
        &["fewer", "Remove its line"],
    );
}

#[test]
fn neither_pefleet_nor_the_kernel_knows_the_files_of_extensions() {
    for file in [
        "crates/pefleet-kernel/src/rules.rs",
        "crates/pefleet/src/files.rs",
        "crates/pefleet/src/main.rs",
        "crates/pefleet/src/drivers/worktree.rs",
    ] {
        for name in FILES_OF_EXTENSIONS {
            let text = format!("\nlet path = dir.join(\"{name}\");");
            assert_told(&told(file, &text), &[&format!("{file}:2"), name]);
        }
        assert!(told(file, "// Like segments.json").is_empty());
    }
    let extension = "crates/pefleet-extensions/src/state.rs";
    assert!(told(extension, "let name = \"prs.json\";").is_empty());
}

#[test]
fn each_module_of_the_extensions_does_only_what_is_its_own() {
    let told = |file: &str, text: &str| {
        let file = format!("crates/pefleet-extensions/src/{file}");
        check_extensions(&[(file, text.into())])
    };
    let environment = "\nuse std::env::var_os;";
    let words = ["src/github/ci.rs:2", "`env::var_os`", "only world.rs"];
    assert_told(&told("github/ci.rs", environment), &words);
    assert!(told("world.rs", environment).is_empty());
    assert!(told("main.rs", "fn f() { std::env::args_os(); }").is_empty());

    for text in [
        "\nuse std::process::{Command, Stdio};",
        "\nfn f() { std::process::Command::new(a); }",
        "use std::process;\nfn f() { process::Command::new(a); }",
    ] {
        let words = ["src/trunk.rs:2", "`process::Command`", "only run.rs"];
        assert_told(&told("trunk.rs", text), &words);
        assert!(told("run.rs", text).is_empty());
    }
    assert!(told("main.rs", "use std::process::ExitCode;").is_empty());

    for text in ["\nuse crate::github::gh;", "\nuse super::{github, run};"] {
        let words = ["src/gate.rs:2", "`github`", "ABOUT_GITHUB"];
        assert_told(&told("gate.rs", text), &words);
        for fine in ["tracker.rs", "github/ci.rs"] {
            assert!(told(fine, text).is_empty(), "{fine}");
        }
    }
    let other = "use crate::run; // not crate::github\nlet a = \"github/ci\";";
    assert!(told("gate.rs", other).is_empty());
}

#[test]
fn the_crates_know_nothing_of_each_other() {
    let told = |from: &str, line: &str| {
        let all = ["pefleet", "pefleet-extensions", "pefleet-kernel"].map(|name| {
            let more = if name == from { line } else { "" };
            let text = format!("[package]\ndescription = \"pefleet\"\n{more}\n");
            (format!("crates/{name}/Cargo.toml"), text)
        });
        check_crates(&all)
    };
    let dependency = |name: &str| format!("[dependencies.{name}]\npath = \"../{name}\"");
    assert!(told("pefleet", &dependency("pefleet-kernel")).is_empty());
    for (from, to) in [
        ("pefleet", "pefleet-extensions"),
        ("pefleet-kernel", "pefleet"),
        ("pefleet-kernel", "pefleet-extensions"),
        ("pefleet-extensions", "pefleet"),
        ("pefleet-extensions", "pefleet-kernel"),
    ] {
        let words = [&format!("crates/{from}/Cargo.toml:3"), &*format!("`{to}`")];
        let both = told(from, &dependency(to));
        assert_told(&both[..1], &words);
        let words = [&format!("crates/{from}/Cargo.toml:4"), &*format!("`{to}`")];
        let other_name = format!("[dev-dependencies]\nx = {{ package = \"{to}\", path = \"..\" }}");
        assert_told(&told(from, &other_name), &words);
    }
    let comment = "[dependencies]\n# not pefleet";
    assert!(told("pefleet-extensions", comment).is_empty());
}

#[test]
fn the_kernel_does_no_input_or_output_and_knows_no_tool() {
    let file = "crates/pefleet-kernel/src/decide/round.rs";
    let words = ["decide/round.rs:1", "std::fs", "kernel"];
    assert_told(&told(file, "use std::fs::File;"), &words);
    assert_told(&told(file, "use std::{collections::BTreeMap, fs};"), &words);
    for part in OUTSIDE {
        let text = format!("fn f() {{ std::{part}::a() }}");
        assert_told(&told(file, &text), &[&format!("std::{part}")]);
    }
    for word in PRINTING {
        let text = format!("{word}(\"a\");");
        assert_told(&told(file, &text), &[&format!("uses {word}.")]);
    }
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
    let other = "use crate::{rounds, verdicts};";
    assert_told(&with(other), &["`verdicts`"]);
    assert_told(&with(""), &["`facts`", "`rounds`", "EXCEPTIONS"]);
}

#[test]
fn a_driver_gets_the_environment_from_the_caller() {
    let file = "crates/pefleet/src/drivers/tmux.rs";
    let told = |file: &str, text: &str, known: &[(&str, &str, &str)]| {
        check_environment(&[(file.into(), text.into())], known)
    };
    for text in [
        "\nfn f() { std::env::var(\"TMUX\"); }",
        "use std::env;\nfn f() { env::vars_os(); }",
        "\nuse std::env::{self, var_os};",
        "\nuse std::{env::var, fs};",
        "\nfn f() { std::env::temp_dir(); }",
    ] {
        let words = ["drivers/tmux.rs:2", "`env::", "caller", "ENVIRONMENT"];
        assert_told(&told(file, text, &[]), &words);
        assert!(told("crates/pefleet/src/inbox_view.rs", text, &[]).is_empty());
    }
    for fine in [
        "use std::env;\nfn f() { env::split_paths(a); }",
        "fn f() {} // like std::env::var",
        "#[cfg(test)]\nmod tests {\n    use std::env::var;\n}",
    ] {
        assert!(told(file, fine, &[]).is_empty(), "{fine}");
    }

    let known = [(file, "TMUX", "a reason")];
    let text = "fn f() { std::env::var(\"TMUX\"); }";
    assert!(told(file, text, &known).is_empty());
    let more = format!("{text}\nfn g() {{ std::env::var(\"TMPDIR\"); }}");
    assert_told(&told(file, &more, &known), &["drivers/tmux.rs:2"]);
    let words = ["drivers/tmux.rs", "`TMUX`", "Remove", "ENVIRONMENT"];
    assert_told(&told(file, "", &known), &words);
}

#[test]
fn modules_do_not_use_each_other_in_a_circle() {
    let told = |modules: &[(&str, &str)], known: &[(&str, &str)]| {
        let file = |name: &str| format!("crates/pefleet/src/{name}.rs");
        let files = modules
            .iter()
            .map(|(name, text)| (file(name), text.to_string()));
        check_circles(&files.collect::<Vec<_>>(), known)
    };
    let two = [
        ("chain", "\nuse crate::{launch, store};"),
        ("launch", "use super::chain::Halt;"),
    ];
    let problems = told(&two, &[]);
    assert_eq!(problems.len(), 2, "{problems:#?}");
    let words = [
        "src/chain.rs:2",
        "`chain` uses `launch` uses `chain`",
        "CIRCLES",
    ];
    assert_told(&problems[..1], &words);
    let both = [("chain", "launch"), ("launch", "chain")];
    assert!(told(&two, &both).is_empty());
    assert_told(&told(&two, &both[..1]), &["src/launch.rs:1"]);

    // A third one joins them.
    let three = [two[0], two[1], ("setup", "use crate::chain;")];
    assert!(told(&three, &both).is_empty());
    let launch = ("launch", "use crate::{chain, setup};");
    let problems = told(&[two[0], launch, three[2]], &both);
    assert_eq!(problems.len(), 2, "{problems:#?}");
    assert_told(&problems[..1], &["`launch` uses `setup` uses `chain` uses"]);
    assert_told(&problems[1..], &["`setup` uses `chain` uses `launch` uses"]);

    let problems = told(&two[..1], &both);
    assert_eq!(problems.len(), 2, "{problems:#?}");
    assert_told(&problems[..1], &["`chain` uses `launch`", "Remove"]);
    let fine = [
        ("inbox_view/inbox", "use crate::inbox_view::full;"),
        ("inbox_view", "use crate::screen; // and crate::chain"),
        ("chain", "use crate::inbox_view;"),
    ];
    assert!(told(&fine, &[]).is_empty());
}
