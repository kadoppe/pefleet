//! What the documents of the repository say about each other: links between them, and the sections that the skills
//! name by their titles. Nothing here needs the network, so links to other places are not followed. The scripts are
//! read too, for a mistake that only bash 3.2 makes something of.

use crate::common;

use std::collections::BTreeMap;

use common::{read, root, run_git};
use pefleet::files::NOTES;

/// Links to this repository on GitHub that end in an anchor lead to the README
const README_ON_GITHUB: &str = "https://github.com/kadoppe/pefleet#";

/// What is in a document, without what is in blocks of code. Links are found if they look like `[text](target)` or are
/// in an attribute of HTML, and code in backticks if it ends on the same line.
#[derive(Default)]
struct Page {
    titles: Vec<String>,
    /// Those of headings, and those that `<a name>` sets
    anchors: Vec<String>,
    links: Vec<String>,
}

impl Page {
    fn new(text: &str) -> Self {
        let mut page = Self::default();
        let mut code = false;
        for line in text.lines() {
            if line.trim_start().starts_with("```") {
                code = !code;
            } else if !code {
                page.line(line);
            }
        }
        page
    }

    fn line(&mut self, line: &str) {
        let title = line.trim_start_matches('#').strip_prefix(' ');
        if let Some(title) = title.filter(|_| line.starts_with('#')) {
            self.titles.push(title.trim().into());
            self.anchors.push(anchor(title));
        }
        let line = without_code(line);
        self.anchors.extend(between(&line, "<a name=\"", '"'));
        for begin in ["](", "href=\"", "src=\"", "srcset=\""] {
            let end = if begin == "](" { ')' } else { '"' };
            self.links.extend(between(&line, begin, end));
        }
    }
}

/// The anchor that GitHub gives a heading
fn anchor(heading: &str) -> String {
    let kept = heading.trim().to_lowercase();
    let kept = kept
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'));
    kept.map(|c| if c == ' ' { '-' } else { c }).collect()
}

/// The line without what is in backticks. A backtick without a second one is text.
fn without_code(line: &str) -> String {
    let mut parts = line.split('`');
    let mut kept = parts.next().unwrap_or_default().to_string();
    while let Some(code) = parts.next() {
        match parts.next() {
            Some(text) => kept += text,
            None => kept += code,
        }
    }
    kept
}

/// What is between each `begin` and the next `end`
fn between(text: &str, begin: &str, end: char) -> Vec<String> {
    let rest = text.split(begin).skip(1);
    let found = rest.filter_map(|rest| Some(rest.split_once(end)?.0.to_string()));
    found.collect()
}

/// Every file of the repository, also one that is not committed yet, but none that git ignores
fn files() -> Vec<String> {
    let words = ["ls-files", "-z", "-co", "--exclude-standard"];
    let all = run_git(&root(), &words);
    let there = all.split('\0').filter(|file| root().join(file).is_file());
    there.map(String::from).collect()
}

/// The documents by their paths, without links to another one such as AGENTS.md
fn pages(files: &[String]) -> BTreeMap<&str, Page> {
    let documents = files.iter().filter(|file| file.ends_with(".md"));
    let own = documents.filter(|file| !root().join(file).is_symlink());
    own.map(|file| (file.as_str(), Page::new(&read(&root().join(file)))))
        .collect()
}

/// The path from the top of the repository that a link in `from` leads to, or nothing if it leads out of it
fn target(from: &str, link: &str) -> Option<String> {
    let mut path: Vec<&str> = from.split('/').collect();
    path.pop();
    for part in link.split('/') {
        match part {
            "" | "." => {}
            ".." => drop(path.pop()?),
            part => path.push(part),
        }
    }
    Some(path.join("/"))
}

/// Whether a link in `from` leads to no file or to no anchor there
fn broken(from: &str, link: &str, files: &[String], pages: &BTreeMap<&str, Page>) -> bool {
    let (file, wanted) = match link.strip_prefix(README_ON_GITHUB) {
        Some(wanted) => ("README.md".into(), wanted),
        None if link.contains("://") || link.starts_with("mailto:") => return false,
        None => match link.split_once('#').unwrap_or((link, "")) {
            ("", wanted) => (from.into(), wanted),
            (file, wanted) => match target(from, file) {
                Some(file) => (file, wanted),
                None => return true,
            },
        },
    };
    let directory = format!("{file}/");
    // Compared with the names that git has: on macOS, a file is also found by a name in the wrong case.
    let mut names = files.iter();
    let there = names.any(|name| *name == file || name.starts_with(&directory));
    let page = pages.get(file.as_str());
    let leads = wanted.is_empty() || page.is_some_and(|p| p.anchors.iter().any(|a| a == wanted));
    !there || !leads
}

#[test]
fn links_lead_somewhere() {
    let files = files();
    let pages = pages(&files);
    let mut links: Vec<(&str, String)> = Vec::new();
    for (file, page) in &pages {
        links.extend(page.links.iter().map(|link| (*file, link.clone())));
    }
    assert!(links.len() > 100, "only {} links found", links.len());
    // The formula sends people with an Intel Mac to the README.
    let formula = "packaging/Formula/pefleet.rb";
    let anchors = between(&read(&root().join(formula)), README_ON_GITHUB, ')');
    assert!(!anchors.is_empty(), "no link to the README in {formula}");
    links.extend(
        anchors
            .iter()
            .map(|a| (formula, format!("{README_ON_GITHUB}{a}"))),
    );

    links.retain(|(file, link)| broken(file, link, &files, &pages));
    assert!(links.is_empty(), "lead nowhere: {links:#?}");
}

/// With the same title twice, GitHub gives the second one another anchor. Versions in the changelog repeat theirs.
#[test]
fn a_page_has_each_anchor_once() {
    let files = files();
    let mut twice = Vec::new();
    for (file, page) in pages(&files) {
        let mut anchors = page.anchors;
        anchors.sort();
        let same = anchors.windows(2).filter(|two| two[0] == two[1]);
        twice.extend(same.map(|two| format!("{file}#{}", two[0])));
    }
    twice.retain(|anchor| !anchor.starts_with("CHANGELOG.md#"));
    assert!(twice.is_empty(), "there twice: {twice:#?}");
}

/// The skills name sections by their titles, because they also have to work with other versions of pefleet. An agent
/// looks for the title in the README, which has it as a heading or in its table of pages.
#[test]
fn the_sections_that_the_skills_name_are_there() {
    let files = files();
    let pages = pages(&files);
    let mut named = 0;
    let mut missing = Vec::new();
    // Also the files next to a skill that it tells an agent to read
    let is_text =
        |file: &&String| file.starts_with("claude-plugin/skills/") && file.ends_with(".md");
    for skill in files.iter().filter(is_text) {
        let text = read(&root().join(skill));
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        for (place, only_readme) in [("README", true), ("documentation", false)] {
            let before: Vec<_> = text.split(&format!("\" in the {place}")).collect();
            for before in &before[..before.len() - 1] {
                let title = before.rsplit('"').next().unwrap_or_default().to_string();
                let mut documents = pages.iter().filter(|(file, _)| {
                    **file == "README.md" || !only_readme && file.starts_with("docs/")
                });
                named += 1;
                let listed = pages["README.md"].anchors.contains(&anchor(&title));
                if !listed || !documents.any(|(_, page)| page.titles.contains(&title)) {
                    missing.push(format!("{skill}: \"{title}\" in the {place}"));
                }
            }
        }
    }
    assert!(named > 5, "only {named} sections found in the skills");
    assert!(missing.is_empty(), "no such section: {missing:#?}");
}

/// Each skill has to stand alone, so this section is a copy in all of them.
#[test]
fn the_skills_begin_in_the_same_way() {
    let files = files();
    let skills = files.iter().filter(|file| file.ends_with("/SKILL.md"));
    let mut sections: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for skill in skills {
        let text = read(&root().join(skill));
        let found = text
            .split_once("\n## Before you begin\n")
            .and_then(|(_, rest)| Some(rest.split_once("\n## ")?.0.to_string()));
        let section = found.unwrap_or_else(|| panic!("{skill} has no such section"));
        sections.entry(section).or_default().push(skill);
    }
    let count: usize = sections.values().map(Vec::len).sum();
    assert!(count >= 5, "only {count} skills found");
    let groups: Vec<_> = sections.values().collect();
    assert!(groups.len() == 1, "not the same in all skills: {groups:?}");
}

/// People get the skills and pefleet separately, so the skills name the file themselves. After a compaction, only the
/// beginning of a skill is left.
#[test]
fn the_skills_and_the_documentation_name_the_notes_as_pefleet_does() {
    for (skill, next) in [
        ("operate", "\n## Not without being told\n"),
        ("add-goals", "\n## 1. Does it fit?\n"),
    ] {
        let text = read(&root().join(format!("claude-plugin/skills/{skill}/SKILL.md")));
        let (start, _) = text.split_once(next).unwrap();
        let name = format!("**If `STATE/{NOTES}` exists, read ");
        assert!(start.contains(&name), "{skill} does not name {NOTES}");
    }
    let operating = read(&root().join("docs/OPERATING.md"));
    assert!(operating.contains(&format!("`$PEFLEET_HOME/{NOTES}`")));
}

/// Two skills say it before the first worker starts.
#[test]
fn the_skills_say_the_same_about_what_a_worker_may_do() {
    let said = ["setup", "learn"].map(|name| {
        let text = read(&root().join(format!("claude-plugin/skills/{name}/SKILL.md")));
        let mut lines = text.lines();
        let line = lines.find(|line| line.starts_with("> **A worker is"));
        line.map(String::from)
            .unwrap_or_else(|| panic!("{name} does not say it"))
    });
    assert_eq!(said[0], said[1]);
}

/// An issue from the skill has to look like one from the form.
#[test]
fn the_skill_for_feedback_has_the_questions_of_the_forms() {
    let skill = read(&root().join("claude-plugin/skills/give-feedback/SKILL.md"));
    for form in ["bug", "idea"] {
        let path = format!(".github/ISSUE_TEMPLATE/{form}.yml");
        let labels = between(&read(&root().join(&path)), "      label: ", '\n');
        assert!(labels.len() >= 2, "only {labels:?} in {path}");
        for label in labels {
            assert!(
                skill.contains(&format!("\"{label}\"")),
                "not in the skill: {label}, from {path}"
            );
        }
    }
}

/// An issue that an agent writes has the same headings as one from the form. The first two fields of the form are questions
/// about the problem, which needs no heading.
#[test]
fn the_skill_for_goals_has_the_parts_of_an_issue() {
    let form = read(&root().join(".github/ISSUE_TEMPLATE/idea.yml"));
    let parts = between(&form, "      label: ", '\n').split_off(2);
    assert_eq!(parts.len(), 4, "{parts:?}");
    let skill = read(&root().join("claude-plugin/skills/add-goals/SKILL.md"));
    for part in parts {
        assert!(
            skill.contains(&format!("| `### {part}` |")),
            "not in the skill: {part}"
        );
    }
}

/// A run that nobody watches may call only what the documentation lists. So it has to list what the skill calls, in the
/// same form, and nothing else.
#[test]
fn what_a_daily_run_may_call_is_what_the_skill_calls() {
    let skill = read(&root().join("claude-plugin/skills/give-feedback/SKILL.md"));
    let page = read(&root().join("docs/OPERATING.md"));
    let (_, page) = page.split_once("--allowedTools ").unwrap();
    let (allowed, refused) = page.split_once("--disallowedTools ").unwrap();
    for command in ["gh issue create", "gh issue new", "gh api"] {
        let rule = format!("\"Bash({command} *)\"");
        assert!(refused.contains(&rule), "{command} is not refused");
    }
    let rules = between(allowed, "\"Bash(", ')');
    // Does a command begin, go on and end as the rule says?
    let fits = |rule: &str, command: &str| {
        let (begin, end) = rule.split_once('*').unwrap_or((rule, ""));
        let rest = command.strip_prefix(begin);
        rest.is_some_and(|rest| rest.ends_with(end) && (rule.contains('*') || rest.is_empty()))
    };
    let (_, own) = skill.split_once("\n## For this skill\n").unwrap();
    // Only the two display commands in the attended section may be absent from the daily rules.
    let (before_inbox, inbox) = own
        .split_once("### Read the inbox with the person present")
        .unwrap();
    let (inbox, after_inbox) = inbox.split_once("### Match the evidence").unwrap();
    assert!(inbox.contains("skip these two commands in unattended runs"));
    let own = format!(
        "{before_inbox}{}{after_inbox}",
        inbox
            .replace("`pefleet inbox --here`", "")
            .replace("`pefleet ask ID`", "")
    );
    // The one with "@me" is for after filing, when somebody is there.
    let begins = ["pefleet ", "printenv ", "gh issue list ", "gh issue view "];
    let is_call =
        |code: &&str| begins.iter().any(|begin| code.starts_with(begin)) && !code.contains("@me");
    let called: Vec<_> = own.split('`').filter(is_call).collect();
    for command in &called {
        let fitting = rules.iter().any(|rule| fits(rule, command));
        assert!(fitting, "no rule for {command}");
    }
    // These are in "Before you begin", which all skills have.
    let before = ["pefleet help", "pefleet check", "pefleet --version"];
    for rule in &rules {
        let mut used = before.iter().chain(&called);
        assert!(
            used.any(|command| fits(rule, command)),
            "the skill does not call {rule}"
        );
    }
    assert!(allowed.contains("\"Edit(~/.local/state/pefleet/feedback/**)\""));
}

/// What only agents have to know, so no other page says it. Everything else in that section is a pointer.
const FOR_AGENTS_ONLY: [&str; 2] = [
    "- Write the output of a test run to a file and read that. Do not run the tests again to see more of it.",
    "- Try things out with the stand-ins in `tests/`, not with the Herdr, Rex or queue of the person you work for.",
];

/// Every agent reads CLAUDE.md at the start, and CONTRIBUTING.md only if a link leads there. So the one says what to do,
/// and the other how and why, and nobody has to change both. Whether a line repeats a short detail, or links to the wrong
/// section, is for a review to see.
#[test]
fn what_agents_read_first_only_points_to_the_details() {
    const LONGEST: usize = 120;
    let text = read(&root().join("CLAUDE.md"));
    let (_, section) = text.split_once("\n## While you work\n").unwrap();
    let (section, _) = section.split_once("\n## ").unwrap();
    let lines: Vec<_> = section.lines().filter(|line| !line.is_empty()).collect();
    assert!(lines.len() > 5, "only {lines:?} found");
    for line in &lines {
        assert!(line.starts_with("- "), "not a point of its own: {line}");
        let targets = between(&without_code(line), "](", ')');
        let leads = targets.iter().any(|to| to.starts_with("CONTRIBUTING.md#"));
        assert!(
            leads || FOR_AGENTS_ONLY.contains(line),
            "put the details into CONTRIBUTING.md and link to the section: {line}"
        );
        // What a person reads, without where the links lead
        let hidden: usize = targets.iter().map(|to| to.chars().count() + 2).sum();
        let length = line.chars().count() - hidden;
        assert!(
            length <= LONGEST,
            "{length} characters instead of {LONGEST}. Details belong in CONTRIBUTING.md: {line}"
        );
    }
    for line in FOR_AGENTS_ONLY {
        assert!(lines.contains(&line), "no longer in CLAUDE.md: {line}");
    }
}

#[test]
fn contributors_can_find_starter_issues_and_both_reporting_routes() {
    let guide = Page::new(&read(&root().join("CONTRIBUTING.md")));
    for link in [
        "CODE_OF_CONDUCT.md",
        "SECURITY.md",
        "https://github.com/kadoppe/pefleet/issues?q=is%3Aissue%20is%3Aopen%20label%3A%22good%20first%20issue%22",
    ] {
        assert!(guide.links.iter().any(|to| to == link), "missing {link}");
    }
    let conduct = Page::new(&read(&root().join("CODE_OF_CONDUCT.md")));
    let report = "https://docs.github.com/en/communities/maintaining-your-safety-on-github/reporting-abuse-or-spam";
    assert!(conduct.links.iter().any(|to| to == report));
}

/// The table in the README is the only list of the pages.
#[test]
fn the_readme_leads_to_every_page_in_docs() {
    let files = files();
    let pages = pages(&files);
    let mut unknown: Vec<_> = pages.keys().filter(|f| f.starts_with("docs/")).collect();
    let links = &pages["README.md"].links;
    unknown.retain(|file| !links.iter().any(|to| to.split('#').next() == Some(**file)));
    assert!(unknown.is_empty(), "no link in README.md: {unknown:#?}");
}

/// Commands that work and that neither the usage nor the page names. This may only become shorter.
const UNNAMED: &[&str] = &[
    "ls",           // a short form of `list`
    "-h",           // the same as `help`
    "--help",       // the same as `help`
    "worker-event", // only the hook of a worker calls it
];

/// The commands as the program looks for them. The words for the help are the only ones that are not read from the source.
fn commands() -> Vec<String> {
    let source = read(&root().join("crates/pefleet/src/commands.rs"));
    let (_, all) = source.split_once("\nfn run_command(").unwrap();
    let (all, _) = all.split_once("\n}\n").unwrap();
    // An arm is one name or several, as in `"list" | "ls" => show_list(engine),`. A long one has a line for each name.
    let arms = all.lines().filter_map(|line| line.strip_prefix("        "));
    let arms = arms.filter(|line| line.starts_with('"') || line.starts_with("| \""));
    let names = arms.map(|line| line.split(" => ").next().unwrap());
    let names = names.flat_map(|arm| arm.split('"').skip(1).step_by(2));
    let mut names: Vec<_> = names.map(String::from).collect();
    // `run` looks at these before.
    names.extend(between(&source, "*command == \"", '"'));
    // So does `main`, which calls each of them `word`.
    let main = read(&root().join("crates/pefleet/src/main.rs"));
    names.extend(between(&main, "word == \"", '"'));
    let views = read(&root().join("crates/pefleet/src/commands/dispatch.rs"));
    names.extend(
        between(&views, "word == \"", '"')
            .into_iter()
            .filter(|word| word != "state"),
    );
    names.extend(["help", "-h", "--help"].map(String::from));
    names
}

/// The settings are in a test in `settings.rs`, where the defaults are.
#[test]
fn every_command_is_in_the_usage_and_on_the_page() {
    let commands = commands();
    for known in ["init", "ls", "extension", "top", "inbox", "--version"] {
        assert!(
            commands.iter().any(|name| name == known),
            "{known} is not found in the source: {commands:?}"
        );
    }
    let first_word = |text: &str| text.split(' ').next().unwrap_or_default().to_string();

    // A command begins after two blanks, and its description after more. Two can share a line: `done <id> / reset <id>`.
    let usage = read(&root().join("crates/pefleet/src/usage.txt"));
    let lines = usage.lines().filter_map(|line| line.strip_prefix("  "));
    let lines = lines.filter(|line| !line.starts_with(' '));
    let calls = lines.flat_map(|line| line.split("  ").next().unwrap().split(" / "));
    let in_usage: Vec<_> = calls.map(first_word).collect();

    // The first column of the table. A `|` within a cell has a backslash before it.
    let page = read(&root().join("docs/REFERENCE.md"));
    let (_, table) = page.split_once("\n| Command | What it does |\n").unwrap();
    let (table, _) = table.split_once("\n\n").unwrap();
    let cells = table.lines().filter_map(|row| row.split(" | ").next());
    let calls = cells.flat_map(|cell| cell.split('`').skip(1).step_by(2));
    let on_page: Vec<_> = calls.map(first_word).collect();

    let mut problems = Vec::new();
    for name in &commands {
        for (place, named) in [
            ("crates/pefleet/src/usage.txt", &in_usage),
            ("the table of commands in docs/REFERENCE.md", &on_page),
        ] {
            let there = named.contains(name);
            match UNNAMED.contains(&name.as_str()) {
                false if !there => problems.push(format!("`{name}` is not in {place}. Add it.")),
                true if there => problems.push(format!(
                    "`{name}` is in {place} now. Good. Remove it from UNNAMED in {}.",
                    file!()
                )),
                _ => {}
            }
        }
    }
    let gone = UNNAMED
        .iter()
        .filter(|name| !commands.iter().any(|c| c == *name));
    problems.extend(gone.map(|name| {
        format!(
            "there is no command `{name}` any more. Remove it from UNNAMED in {}.",
            file!()
        )
    }));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The settings of extensions with this text. A script has a default for each in its code, and one that is written in Rust
/// has a list in the small file that starts it.
fn settings_of_extensions(text: &str) -> Vec<String> {
    let is_name = |name: &str| name.chars().all(|c| c.is_ascii_uppercase() || c == '_');
    let parts = text.split("${PEFLEET_").skip(1);
    let in_code = parts.filter_map(|part| part.split_once(":="));
    let lines = text
        .lines()
        .filter_map(|line| line.strip_prefix("#   PEFLEET_"));
    let in_lists = lines.filter_map(|line| line.split_once(' '));
    let names = in_code.chain(in_lists).map(|(name, _)| name);
    let names = names.filter(|name| is_name(name));
    names.map(|name| format!("`PEFLEET_{name}`")).collect()
}

/// A person can set what has a default there, and finds it only in the documentation.
#[test]
fn the_settings_of_the_shipped_extensions_are_on_a_page() {
    let files = files();
    let text = |start: &'static str| {
        let files = files.iter().filter(move |file| file.starts_with(start));
        files
            .map(|file| read(&root().join(file)) + "\n")
            .collect::<String>()
    };
    let (extensions, docs) = (text("extensions/"), text("docs/"));
    let names = settings_of_extensions(&extensions);
    assert!(names.len() > 5, "only {names:?} found");
    let small = settings_of_extensions(&text("extensions/github/conflicts"));
    assert_eq!(small, ["`PEFLEET_GITHUB_RETRY_SECS`"]);
    let missing: Vec<_> = names.iter().filter(|name| !docs.contains(*name)).collect();
    assert!(missing.is_empty(), "on no page in docs/: {missing:?}");
}

/// GitHub shows the drawing as an image, where no script runs and nothing is fetched. A name without its keyframes would
/// leave a part of the story standing from the beginning, and an animation with another length would drift away.
#[test]
fn the_drawing_in_the_readme_stands_alone() {
    let drawing = read(&root().join("docs/story.svg"));
    let rest = drawing.replace("xmlns=\"http://www.w3.org/2000/svg\"", "");
    for outside in [
        "<script",
        "<foreignObject",
        "//",
        "data:",
        "@import",
        "@font-face",
    ] {
        assert!(!rest.contains(outside), "{outside} in docs/story.svg");
    }
    let (still, moving) = drawing
        .split_once("@media (prefers-reduced-motion: no-preference)")
        .expect("nothing is said about people who want less motion");
    assert!(!still.contains("animation:") && !still.contains("animation-name:"));
    assert_eq!(moving.matches("animation: ").count(), 1);
    assert!(!moving.contains("animation-duration") && !moving.contains("animation-delay"));
    let names = between(moving, "animation-name: ", ' ');
    assert!(!names.is_empty());
    for name in names {
        let frames = format!("@keyframes {name} {{");
        assert_eq!(moving.matches(&frames).count(), 1, "{frames}");
    }
}

/// bash 3.2 takes the first byte of a character that is not ASCII as a part of the name before it, as in `$name…`.
/// With braces, it does not.
#[test]
fn scripts_put_braces_around_a_variable_before_such_a_character() {
    let mut files = files();
    files.retain(|file| {
        let dir = file.split('/').next().unwrap();
        ["tests", "extensions", "packaging", "examples"].contains(&dir)
    });
    for script in [
        "tests/cargo.sh",
        "extensions/github/ci",
        "packaging/pack.sh",
    ] {
        assert!(files.iter().any(|file| file == script), "{script}");
    }
    for file in files {
        // Whatever else lies there need not be a text.
        let text = std::fs::read(root().join(&file)).unwrap();
        for (n, line) in String::from_utf8_lossy(&text).lines().enumerate() {
            for (_, name) in line.match_indices('$').map(|(at, _)| line.split_at(at + 1)) {
                let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
                let after = name.trim_start_matches(word);
                let is_name =
                    after.len() < name.len() && !name.starts_with(|c: char| c.is_ascii_digit());
                let touches = is_name && after.starts_with(|c: char| !c.is_ascii());
                assert!(!touches, "{file}:{}: {line}", n + 1);
            }
        }
    }
}
