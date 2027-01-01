//! Whether the skills for agents know what pefleet can do. An agent does not use what no skill names. So each command,
//! option, event of `wait` and setting is named in a skill, or in [`OMITTED`] with the reason why not. Of the settings,
//! these are the ones in the table of docs/REFERENCE.md, and not those that a shipped extension reads.
//!
//! This reads files and runs nothing. It cannot see whether a skill says the right thing, or whether `wait` has an event
//! that its table in docs/OPERATING.md lacks. A review has to look for that.

use crate::common;

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use common::{read, root};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Command,
    /// With its command before it, as in `add --after`
    Option,
    Event,
    Setting,
}

type Omitted<'a> = (Kind, &'a [&'a str], &'a str);

/// What no skill names on purpose, and why. A command that is here covers its options.
const OMITTED: &[Omitted] = &[
    (Kind::Command, &["tick"], "the daemon does the rounds"),
    (
        Kind::Command,
        &["tidy"],
        "each round does it, and `clean` is for what is left",
    ),
    (
        Kind::Command,
        &["extension new"],
        "writing an extension is a work of its own, and docs/EXTENSIONS.md has all of it",
    ),
    (
        Kind::Option,
        &[
            "state --all",
            "state --span",
            "state --work",
            "state --stream",
        ],
        "withdrawal checks only the current queue and needs no activity history",
    ),
    (
        Kind::Option,
        &["extension run --watch", "extension run --base"],
        "for whoever writes an extension, like `extension new`",
    ),
    (
        Kind::Option,
        &["card --to", "card --with"],
        "for programs that ask a person and read the answer themselves. The skill says to leave such a card alone",
    ),
    (
        Kind::Option,
        &["card --answer", "card --park"],
        "for the worker that was asked something, and its request has the whole command",
    ),
    (
        Kind::Setting,
        &["PEFLEET_CARD_CHECK", "PEFLEET_ISSUE_CHECK"],
        "the person decides who looks at the texts. What the check finds is in what the command prints",
    ),
    (
        Kind::Option,
        &["review --base"],
        "for a person at their own terminal, and for scripts",
    ),
    (
        Kind::Option,
        &[
            "adopt --branch",
            "adopt --at",
            "adopt --pipeline",
            "adopt --steps-file",
            "adopt --worktree",
            "adopt --agent",
            "adopt --park",
            "adopt --note",
            "adopt --base-commit",
            "adopt --asked",
            "adopt --prompt-file",
            "adopt --resources",
            "adopt --timeout-min",
            "adopt --cwd",
            "adopt --base",
            "adopt --copy",
            "adopt --setup",
            "adopt --backend",
            "adopt --agent-kind",
            "adopt --agent-args",
            "adopt --ask-person",
        ],
        "the skill names the section \"Taking over existing work\", which has them",
    ),
    (
        Kind::Option,
        &[
            "add --artifact",
            "add --timeout-min",
            "add --cwd",
            "add --copy",
            "add --setup",
            "add --backend",
        ],
        "the pipeline and the settings say it for most goals",
    ),
    (
        Kind::Option,
        &[
            "change --after",
            "change --not-after",
            "change --prompt",
            "change --prompt-file",
            "change --pipeline",
        ],
        "the skill names the section \"Changing a goal in the queue\", which has them",
    ),
    (
        Kind::Option,
        &["opened --json", "times --json"],
        "for programs",
    ),
    (
        Kind::Option,
        &[
            "opened --since",
            "insights --until",
            "insights --compare-until",
            "times --tokens",
        ],
        "only narrows down or adds to what a skill names already",
    ),
    (
        Kind::Option,
        &["card --from"],
        "the person answers in the chat or in `inbox` unless it says something else",
    ),
    (
        Kind::Setting,
        &[
            "PEFLEET_VERDICT_DIR",
            "PEFLEET_WORKTREE_ROOT",
            "PEFLEET_BRANCH_PREFIX",
            "PEFLEET_CLAUDE",
            "PEFLEET_CODEX_HOME",
            "PEFLEET_ORCHESTRATE_NAME",
            "PEFLEET_NOTIFY",
        ],
        "a place or a name that a person chooses",
    ),
    (
        Kind::Setting,
        &[
            "PEFLEET_TICK_SECS",
            "PEFLEET_WATCH_SECS",
            "PEFLEET_TIMEOUT_MIN",
            "PEFLEET_EXTENSION_TIMEOUT_SECS",
            "PEFLEET_SETUP_TIMEOUT_SECS",
            "PEFLEET_VERIFY_SECS",
            "PEFLEET_READ_LINES",
            "PEFLEET_IDLE_GRACE_SECS",
            "PEFLEET_STALL_SECS",
            "PEFLEET_STALL_COMMAND_SECS",
            "PEFLEET_DIALOG_SECS",
            "PEFLEET_COMMAND_WAIT",
            "PEFLEET_TRANSCRIPT_TAIL",
        ],
        "a limit or a switch with a default that fits. `setup` proposes one only for a reason that it has found",
    ),
    (
        Kind::Setting,
        &[
            "PEFLEET_REX_READY_SECS",
            "PEFLEET_REX_ENTER_DELAY",
            "PEFLEET_TMUX_SERVER",
            "PEFLEET_TMUX_CONF",
            "PEFLEET_TMUX_READY_SECS",
            "PEFLEET_TMUX_ENTER_DELAY",
            "PEFLEET_ORCA_READY_SECS",
        ],
        "for one terminal, if something is wrong with it",
    ),
    (
        Kind::Setting,
        &[
            "PEFLEET_WAIT_HUMAN",
            "PEFLEET_TIDY",
            "PEFLEET_PLACES",
            "PEFLEET_PARK_HOLDS",
            "PEFLEET_MAX_ERRANDS",
            "PEFLEET_MERGE_AFTER",
            "PEFLEET_REQUIRE_COMMIT",
            "PEFLEET_BASE",
            "PEFLEET_PROJECT",
            "PEFLEET_APPROVE_IF",
            "PEFLEET_TRACKER_PEOPLE",
        ],
        "how the person wants the queue to work, which an agent does not propose by itself",
    ),
];

/// The section of a skill that has the events, if only to say which file is about one. Elsewhere, words such as `done`
/// and `opened` are commands.
const EVENTS_IN: &str = "\n## Wait without polling\n";

#[test]
fn the_skills_name_what_pefleet_can_do_or_the_list_says_why_not() {
    let usage = read(&root().join("crates/pefleet/src/usage.txt"));
    let operating = read(&root().join("docs/OPERATING.md"));
    let reference = read(&root().join("docs/REFERENCE.md"));
    let dir = root().join("claude-plugin/skills");
    let skills = fs::read_dir(&dir).unwrap();
    let skills: Vec<String> = skills
        .flat_map(|entry| texts(&entry.unwrap().path()))
        .map(|(_, text)| text)
        .collect();

    let names = names(&usage, &operating, &reference);
    // If the form of a source changes, nothing would be missing.
    for (kind, at_least) in [
        (Kind::Command, 30),
        (Kind::Option, 70),
        (Kind::Event, 15),
        (Kind::Setting, 50),
    ] {
        let count = names.iter().filter(|(of, _)| *of == kind).count();
        assert!(count >= at_least, "only {count} names of {kind:?} found");
    }
    let problems = problems(&names, &skills, OMITTED);
    assert!(
        problems.is_empty(),
        "The skills do not fit what pefleet can do. The top of {} explains this.\n\n{}\n",
        file!(),
        problems.join("\n")
    );
}

/// The skill in this directory and the files next to it that it tells an agent to read, with their names
fn texts(skill: &Path) -> Vec<(String, String)> {
    let names = fs::read_dir(skill).unwrap();
    let names = names.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let names = names.filter(|name| name.ends_with(".md"));
    names
        .map(|name| (name.clone(), read(&skill.join(name))))
        .collect()
}

/// What may be in `SKILL.md` of `operate`, in bytes. After a compaction, Claude Code keeps the first 5,000 tokens of a
/// skill. How many bytes a token has depends on the model and the text. For this one, it was about 3 with Opus 5.5, and
/// plain English has more. With this limit, it still fits at 2.8, so nobody has to count tokens.
const LONGEST_OPERATE: usize = 14_000;

#[test]
fn the_skill_operate_survives_a_compaction() {
    let length = read(&root().join("claude-plugin/skills/operate/SKILL.md")).len();
    assert!(
        length <= LONGEST_OPERATE,
        "claude-plugin/skills/operate/SKILL.md has {length} bytes, and the limit is {LONGEST_OPERATE}. After Claude Code \
         has compacted a conversation, only the first 5,000 tokens of a skill are left, and an agent that looks after a \
         queue is compacted several times. Do not raise the limit, but move what is needed only in some situations into \
         a file next to the skill. \"Changing the skills\" in claude-plugin/README.md says what goes where."
    );
}

/// An agent opens such a file only if the table of the skill says when. Without the line at the top, Claude Code asks the
/// person before it reads one, because the plugin is outside of their project. The second slash makes the path absolute.
#[test]
fn the_skill_operate_says_when_to_read_each_file_next_to_it() {
    let texts = texts(&root().join("claude-plugin/skills/operate"));
    let (_, skill) = texts.iter().find(|(name, _)| name == "SKILL.md").unwrap();
    assert!(skill.contains("\nallowed-tools: Read(/${CLAUDE_SKILL_DIR}/**)\n---\n"));
    let (_, table) = skill.split_once("\n| Read | When |\n|---|---|\n").unwrap();
    let rows = table.lines().take_while(|line| line.starts_with('|'));
    let mut named: Vec<_> = rows
        .map(|row| {
            let link = row.strip_prefix("| [").and_then(|row| row.split_once("]("));
            let (name, rest) = link.unwrap_or_else(|| panic!("no link to a file: {row}"));
            let when = rest
                .strip_prefix(name)
                .and_then(|rest| rest.strip_prefix(") | "));
            let says = when.is_some_and(|when| when.len() > " |".len());
            assert!(says, "another file, or not when to read it: {row}");
            name
        })
        .collect();
    named.sort_unstable();
    let mut there: Vec<_> = texts.iter().map(|(name, _)| name.as_str()).collect();
    there.retain(|name| *name != "SKILL.md");
    there.sort_unstable();
    assert!(there.len() > 3, "only {there:?} found");
    assert_eq!(named, there, "the table and the files differ");
}

type Names = BTreeSet<(Kind, String)>;

/// All that a skill can name, from the text of `pefleet help` and the two pages
fn names(usage: &str, operating: &str, reference: &str) -> Names {
    let mut names = of_usage(usage);
    let events = rows(operating, "| Event | Meaning |");
    names.extend(events.map(|event| (Kind::Event, event)));
    let (_, settings) = reference.split_once("\n## Settings\n").unwrap_or_default();
    let settings = rows(settings, "| Variable | Default | Meaning |");
    names.extend(settings.map(|setting| (Kind::Setting, setting)));
    names
}

/// A command stands after two blanks. Its options are in its lines and in those below it.
fn of_usage(usage: &str) -> Names {
    let mut names = Names::new();
    let mut commands: Vec<String> = Vec::new();
    for line in usage.lines() {
        if line.starts_with("State lives") {
            break;
        }
        let begins = line
            .strip_prefix("  ")
            .filter(|rest| !rest.starts_with(' '));
        if let Some(rest) = begins {
            // Two commands in one line, as in `done <id> / reset <id>`
            let calls = rest.split("  ").next().unwrap_or_default().split(" / ");
            commands = calls.filter_map(command).collect();
            names.extend(commands.iter().map(|name| (Kind::Command, name.clone())));
        }
        for option in line
            .split(|c: char| !is_part_of_word(c))
            .filter(|word| is_option(word))
        {
            names.extend(
                commands
                    .iter()
                    .map(|name| (Kind::Option, format!("{name} {option}"))),
            );
        }
    }
    names
}

/// The name at the beginning of a call. That of an extension has two words.
fn command(call: &str) -> Option<String> {
    let mut words = call.split_whitespace();
    let name = words
        .next()
        .filter(|word| word.starts_with(|c: char| c.is_ascii_lowercase()))?;
    Some(match words.next() {
        Some(second) if name == "extension" => format!("{name} {second}"),
        _ => name.into(),
    })
}

fn is_part_of_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

fn is_option(word: &str) -> bool {
    word.strip_prefix("--")
        .is_some_and(|name| name.starts_with(|c: char| c.is_ascii_lowercase()))
}

/// What is in backticks in the first column of the table with this head
fn rows<'a>(page: &'a str, head: &str) -> impl Iterator<Item = String> + 'a {
    let (_, table) = page.split_once(head).unwrap_or_default();
    let rows = table
        .lines()
        .skip(1)
        .take_while(|line| line.starts_with('|'));
    rows.flat_map(|row| code_in(row.split('|').nth(1).unwrap_or_default()))
}

/// What is in backticks in a line
fn code_in(line: &str) -> Vec<String> {
    line.split('`')
        .skip(1)
        .step_by(2)
        .map(String::from)
        .collect()
}

/// The code of a skill, line by line. Plain text does not count, because `next` and `done` are words too.
fn code(skill: &str) -> Vec<Vec<String>> {
    let mut is_block = false;
    let mut lines = Vec::new();
    for line in skill.lines() {
        if line.trim_start().starts_with("```") {
            is_block = !is_block;
        } else if is_block {
            lines.push(vec![line.trim().into()]);
        } else {
            lines.push(code_in(line));
        }
    }
    lines
}

/// Is this in the code as a whole, and not as a part of a longer name?
fn has(code: &str, name: &str) -> bool {
    code.match_indices(name).any(|(at, _)| {
        let (before, after) = (&code[..at], &code[at + name.len()..]);
        !before.ends_with(is_part_of_word) && !after.starts_with(is_part_of_word)
    })
}

/// Does it begin with this command, or have it after `pefleet`?
fn calls(code: &str, command: &str) -> bool {
    let begins = |rest: &str| {
        let after = rest.strip_prefix(command);
        after.is_some_and(|after| !after.starts_with(is_part_of_word))
    };
    begins(code) || code.split("pefleet ").skip(1).any(begins)
}

fn is_named(kind: Kind, name: &str, skills: &[String]) -> bool {
    let any = |fits: &dyn Fn(&[String]) -> bool| {
        skills
            .iter()
            .any(|skill| code(skill).iter().any(|line| fits(line)))
    };
    match kind {
        // With `pefleet` before it at least once, because `state` and `done` are also keys and events
        Kind::Command => any(&|line| {
            line.iter()
                .any(|code| has(code, &format!("pefleet {name}")))
        }),
        // Beside its command, because many commands have a `--json`
        Kind::Option => {
            let (command, option) = name.rsplit_once(' ').unwrap();
            any(&|line| {
                line.iter().any(|code| calls(code, command))
                    && line.iter().any(|code| has(code, option))
            })
        }
        Kind::Event => skills.iter().any(|skill| {
            let section = skill.split_once(EVENTS_IN).map(|(_, rest)| rest);
            let section = section.map(|rest| rest.split("\n## ").next().unwrap_or_default());
            let lines = section.map(code).unwrap_or_default();
            lines.iter().flatten().any(|code| code == name)
        }),
        Kind::Setting => any(&|line| line.iter().any(|code| has(code, name))),
    }
}

fn problems(names: &Names, skills: &[String], omitted: &[Omitted]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut left_out = Names::new();
    for (kind, group, reason) in omitted {
        for name in *group {
            let entry = (*kind, name.to_string());
            if reason.trim().is_empty() {
                problems.push(format!("- OMITTED gives no reason for `{name}`."));
            }
            if !names.contains(&entry) {
                problems.push(format!(
                    "- There is no `{name}` any more. Take it out of OMITTED."
                ));
            } else if is_named(*kind, name, skills) {
                problems.push(format!(
                    "- A skill names `{name}` now. Good. Take it out of OMITTED."
                ));
            }
            left_out.insert(entry);
        }
    }
    for entry in names {
        let (kind, name) = entry;
        let command = match kind {
            Kind::Option => name.rsplit_once(' ').map(|(command, _)| command),
            _ => None,
        };
        let is_covered =
            command.is_some_and(|command| left_out.contains(&(Kind::Command, command.into())));
        if !is_covered && !left_out.contains(entry) && !is_named(*kind, name, skills) {
            let what = match kind {
                Kind::Command => "the command",
                Kind::Option => "the option",
                Kind::Event => "the event of `wait`",
                Kind::Setting => "the setting",
            };
            let place = match kind {
                Kind::Event => ", in its section \"Wait without polling\"",
                _ => "",
            };
            problems.push(format!(
                "- No skill names {what} `{name}`. If an agent should use it, say when in the skill that fits{place}. \"Changing the skills\" in claude-plugin/README.md says how. Otherwise put it into OMITTED, with the reason."
            ));
        }
    }
    problems
}

const USAGE: &str = "\
pefleet: a text

Usage: pefleet <command>
  list                     show them, also with --json
  clean [id...]            remove worktrees
                             --all   of all goals
  done <id> / reset <id>   set it
  extension new NAME       create one
  --version                print the version, not --this

State lives in --that
";
const OPERATING: &str = "| Key | Meaning |\n|---|---|\n| `at` | x |\n\n| Event | Meaning |\n|---|---|\n| `done` | x |\n| `warning`, `error` | `x` |\n\n| `no` | x |\n";
const REFERENCE: &str = "## Commands\n\n## Settings\n\n| Variable | Default | Meaning |\n|---|---|---|\n| **General** | | |\n| `PEFLEET_A` | `1` | x |\n| `PEFLEET_A_B`, `PEFLEET_C` | `1` | `PEFLEET_D` |\n";

#[test]
fn names_come_from_the_usage_and_the_tables() {
    let found: Vec<String> = names(USAGE, OPERATING, REFERENCE)
        .into_iter()
        .map(|(kind, name)| format!("{kind:?} {name}"))
        .collect();
    let expected = [
        "Command clean",
        "Command done",
        "Command extension new",
        "Command list",
        "Command reset",
        "Option clean --all",
        "Option list --json",
        "Event done",
        "Event error",
        "Event warning",
        "Setting PEFLEET_A",
        "Setting PEFLEET_A_B",
        "Setting PEFLEET_C",
    ];
    assert_eq!(found, expected);
}

#[test]
fn a_gap_and_an_entry_that_is_out_of_date_are_found() {
    let names = names(USAGE, OPERATING, REFERENCE);
    let skill = "\
# A skill

Run `pefleet list --json`. `pefleet clean` is for later, `pefleet reset ID` too, and done is a word.

## Wait without polling

- `done`, `error` and `warning` are events.

## Later

```bash
PEFLEET_A_B=1 pefleet extension new x
```

`pefleet done ID` ends it. `PEFLEET_C` is a setting.
";
    let found = |skill: &str, omitted: &[Omitted]| {
        let problems = problems(&names, &[skill.into()], omitted);
        // The first name in backticks is the one that it is about.
        let about = |text: &String| {
            let start = text
                .split(" `")
                .next()
                .unwrap()
                .trim_start_matches("- ")
                .to_string();
            let name = code_in(&text.replace("event of `wait`", "event"))[0].clone();
            format!("{start}: {name}")
        };
        problems.iter().map(about).collect::<Vec<_>>()
    };
    // An option beside another command, and a part of a longer name
    let gaps = [
        "No skill names the option: clean --all",
        "No skill names the setting: PEFLEET_A",
    ];
    assert_eq!(found(skill, &[]), gaps);
    let omitted: &[Omitted] = &[
        (Kind::Option, &["clean --all"], "why"),
        (Kind::Setting, &["PEFLEET_A"], "why"),
    ];
    assert_eq!(found(skill, omitted), [""; 0]);

    // A command, and an event that is only named elsewhere
    let less = skill
        .replace("`pefleet clean` is", "`clean` is")
        .replace("- `done`, ", "- ");
    assert_eq!(
        found(&less, omitted),
        [
            "No skill names the command: clean",
            "No skill names the event of: done"
        ]
    );
    // A command that is left out covers its options.
    let clean: &[Omitted] = &[
        (Kind::Command, &["clean"], "why"),
        (Kind::Event, &["done"], "why"),
        (Kind::Setting, &["PEFLEET_A"], "why"),
    ];
    assert_eq!(found(&less, clean), [""; 0]);

    let stale: &[Omitted] = &[
        (Kind::Option, &["clean --all"], " "),
        (
            Kind::Setting,
            &["PEFLEET_A", "PEFLEET_C", "PEFLEET_GONE"],
            "why",
        ),
    ];
    let expected = [
        "OMITTED gives no reason for: clean --all",
        "A skill names: PEFLEET_C",
        "There is no: PEFLEET_GONE",
    ];
    assert_eq!(found(skill, stale), expected);
}

#[test]
fn queue_delegation_in_both_skills() {
    let skills = root().join("claude-plugin/skills");
    let add = read(&skills.join("add-goals/SKILL.md"));
    let operate = read(&skills.join("operate/SKILL.md"));
    for skill in [&add, &operate] {
        assert!(skill.contains("PEFLEET_DONE"));
        assert!(skill.contains("Leave implementation and tests to queue workers"));
        assert!(skill.contains("private scratch space"));
        assert!(skill.contains("separate coding session"));
    }
    assert!(!add.contains("offer to do it directly"));
    assert!(add.contains("even without a tracker"));
    assert!(add.contains("prepare issues and cards"));
    assert!(!operate.contains("a single action that the person has named"));
}

#[test]
fn both_plugins_ship_the_same_skills() {
    use serde_json::{Value, json};
    use std::os::unix::fs::PermissionsExt;

    let manifest = |file: &str| {
        let path = root().join(file);
        assert!(path.is_file() && !path.is_symlink(), "{file}");
        serde_json::from_str::<Value>(&read(&path)).unwrap()
    };
    let catalog = manifest(".agents/plugins/marketplace.json");
    let claude = manifest(".claude-plugin/marketplace.json");
    for list in [&catalog, &claude] {
        assert_eq!(list["name"], "pefleet");
        assert_eq!(list["plugins"].as_array().unwrap().len(), 1);
        assert_eq!(list["plugins"][0]["name"], "pefleet");
    }
    let entry = &catalog["plugins"][0];
    assert_eq!(entry["source"]["source"], "local");
    assert_eq!(entry["source"]["path"], "./claude-plugin");
    assert_eq!(entry["source"]["path"], claude["plugins"][0]["source"]);
    assert_eq!(entry["policy"]["installation"], "AVAILABLE");
    assert_eq!(entry["policy"]["authentication"], "ON_INSTALL");

    let mut shared = manifest("claude-plugin/.claude-plugin/plugin.json");
    assert_eq!(shared["name"], "pefleet");
    assert!(shared.get("version").is_none());
    assert!(shared.get("skills").is_none());
    shared["skills"] = json!("./skills/");
    assert_eq!(manifest("claude-plugin/.codex-plugin/plugin.json"), shared);

    // A link into the checkout may work there and break in the installed copy.
    fn inventory(dir: &Path) -> BTreeSet<String> {
        let mut files = BTreeSet::new();
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            let name = entry.file_name().into_string().unwrap();
            if kind.is_dir() {
                for file in inventory(&entry.path()) {
                    files.insert(format!("{name}/{file}"));
                }
            } else {
                assert!(kind.is_file(), "not a regular file: {:?}", entry.path());
                files.insert(name);
            }
        }
        files
    }

    let package = root().join("claude-plugin");
    assert!(!package.is_symlink());
    // A portable manifest here would take precedence over the Codex one checked above.
    assert!(!package.join("plugin.json").try_exists().unwrap());
    let skills = package.join("skills");
    assert!(!skills.is_symlink());
    let actual = inventory(&skills);
    let mut expected = BTreeSet::new();
    for name in [
        "add-goals",
        "give-feedback",
        "guide",
        "learn",
        "operate",
        "setup",
    ] {
        let file = format!("{name}/SKILL.md");
        let text = read(&skills.join(&file));
        let header = text
            .strip_prefix("---\n")
            .unwrap()
            .split_once("\n---\n")
            .unwrap()
            .0;
        let names: Vec<_> = header
            .lines()
            .filter_map(|line| line.strip_prefix("name: "))
            .collect();
        assert_eq!(names, [name], "{file}");
        assert!(
            header.lines().any(|line| line
                .strip_prefix("description: ")
                .is_some_and(|s| !s.trim().is_empty())),
            "{file}"
        );
        expected.insert(file);
    }
    for topic in [
        "cards", "events", "gate", "merge", "parked", "release", "repair", "slow", "update",
        "withdraw",
    ] {
        expected.insert(format!("operate/{topic}.md"));
    }
    expected.insert("operate/scripts/withdraw.py".to_owned());
    expected.insert("operate/scripts/codex_wake.py".to_owned());
    expected.insert("operate/scripts/codex_hint.py".to_owned());
    expected.insert("add-goals/planned.md".to_owned());
    expected.insert("add-goals/scripts/file-issue.py".to_owned());
    for helper in [
        "common.jq",
        "private.jq",
        "private.sh",
        "sessions.jq",
        "sessions.sh",
    ] {
        let file = format!("give-feedback/scripts/{helper}");
        if helper.ends_with(".sh") {
            let mode = skills.join(&file).metadata().unwrap().permissions().mode();
            assert_ne!(mode & 0o100, 0, "{file}");
        }
        expected.insert(file);
    }
    assert_eq!(actual, expected);
}

#[test]
fn feedback_reads_one_decision_at_a_time() {
    let skill = read(&root().join("claude-plugin/skills/give-feedback/SKILL.md"));
    let (_, collect) = skill.split_once("## 2. Collect").unwrap();
    let (collect, find) = collect.split_once("## 3. Find").unwrap();
    for rule in [
        "non-interactive",
        "Never use `card --take`",
        "`gate_since`",
        "`STATE/history.jsonl`",
        "earlier wording",
    ] {
        assert!(collect.contains(rule), "missing {rule}");
    }
    for rule in [
        "once per decision",
        "routine review",
        "how to verify",
        "raw text",
    ] {
        assert!(find.contains(rule), "missing {rule}");
    }
}

#[test]
fn monitoring_explains_automatic_starts_and_keeps_shared_hints_opt_in() {
    let operate = root().join("claude-plugin/skills/operate");
    for path in [
        operate.join("SKILL.md"),
        operate.join("events.md"),
        root().join("claude-plugin/skills/setup/SKILL.md"),
        root().join("docs/OPERATING.md"),
    ] {
        let text = read(&path);
        for rule in ["automatic starts", "conversation", "queue"] {
            assert!(text.contains(rule), "{} missing {rule}", path.display());
        }
    }
    for path in [
        operate.join("SKILL.md"),
        operate.join("cards.md"),
        operate.join("events.md"),
        root().join("claude-plugin/skills/setup/SKILL.md"),
        root().join("docs/OPERATING.md"),
        root().join("crates/pefleet/src/usage.txt"),
    ] {
        let text = read(&path)
            .to_lowercase()
            .replace("-paid-notice", "-notice");
        for term in [
            "paid ",
            "billing",
            "usage-based",
            "plan allowance",
            "cost limit",
            "token cost",
        ] {
            assert!(
                !text.contains(term),
                "unexpected wording in {}",
                path.display()
            );
        }
    }
    let events = read(&operate.join("events.md"));
    for rule in [
        "--allow-shared-paid-notices EPOCH",
        "--resume-shared RUN GENERATION EPOCH",
        "shared_hint",
        "Do not ask again",
        "pefleet monitor revoke RUN",
        "pefleet monitor off",
        "third failure",
        "Claude Code",
        "Codex CLI",
    ] {
        assert!(events.contains(rule), "missing {rule}");
    }
}

#[test]
fn bounded_handoff_is_offered_once_before_yielding() {
    let skills = root().join("claude-plugin/skills");
    let events = read(&skills.join("operate/events.md"));
    for rule in [
        "Before yielding",
        "offer continuing hints once",
        "even with a recent scan",
        "refusal",
        "existing consent",
        "foreground recovery only",
    ] {
        assert!(events.contains(rule), "missing {rule}");
    }
    for path in ["guide/SKILL.md", "operate/SKILL.md"] {
        assert!(read(&skills.join(path)).contains("before yielding"));
    }
}

#[test]
fn the_japanese_card_edit_keeps_names_and_distinguishes_reading_from_acting() {
    let operate = root().join("claude-plugin/skills/operate");
    assert!(read(&operate.join("SKILL.md")).contains("(../operate/cards.md)"));
    let cards = read(&operate.join("cards.md"));
    assert!(cards.contains("including replacements and edits after a checker finding"));

    let docs = read(&root().join("docs/OPERATING.md"));
    let (_, example) = docs.split_once("**Hypothetical Japanese edit.**").unwrap();
    let (_, example) = example.split_once("**Before**").unwrap();
    let (before, rest) = example.split_once("**After**").unwrap();
    let after = rest.split_once("\n\n").unwrap().0;
    for name in [
        "Codex CLI",
        "inbox",
        "Planned intake",
        "pefleet monitor status",
        "Last collected",
    ] {
        assert!(before.contains(name) && after.contains(name), "{name}");
    }
    for detail in [
        "idle Codex CLI session will wake",
        "operator asked in inbox",
        "You saved your reply",
        "operator reads your reply",
        "checks the latest report",
        "pefleet warns you",
        "check regularly yourself",
        "last acknowledged batch ID and time",
        "none confirmed",
    ] {
        assert!(after.contains(detail), "{detail}");
    }
}

#[test]
fn card_context_survives_the_brief_and_revisions() {
    let skills = root().join("claude-plugin/skills");
    let brief = read(&skills.join("add-goals/SKILL.md"));
    let cards = read(&skills.join("operate/cards.md"));
    for text in [&brief, &cards] {
        assert!(text.contains("outside inspiration"));
        assert!(text.contains("hypothetical examples"));
    }
    assert!(cards.contains("in `decide`"));
    assert!(cards.contains("declining or waiting"));
    assert!(cards.contains("include the clarification"));
    for rule in [
        "clarification --pending",
        "clarification --record",
        "card --guidance operator",
        "gap-background",
        "Answer or relay first",
        "never interpolate user text",
    ] {
        assert!(cards.contains(rule), "{rule}");
    }
    let feedback = read(&skills.join("give-feedback/SKILL.md"));
    assert!(
        feedback.contains("clarifications.findings") && feedback.contains("Never add snapshots")
    );
}

#[test]
fn inbox_replies_and_gate_reviews_use_the_same_ordinary_gate_rule() {
    let operate = root().join("claude-plugin/skills/operate");
    let cards = read(&operate.join("cards.md"));
    let gate = read(&operate.join("gate.md"));
    let rule = "(gate.md#written-decisions-at-ordinary-gates)";
    assert!(cards.contains(rule));
    assert!(gate.contains("(#written-decisions-at-ordinary-gates)"));
    let section = gate
        .split_once("## Written decisions at ordinary gates")
        .unwrap()
        .1
        .split("\n## ")
        .next()
        .unwrap();
    for check in [
        "card --take",
        "worker",
        "since",
        "commit",
        "REVIEW",
        "later",
        "card.decide",
        "without asking again in chat",
        "pending or applied",
        "--from-answer",
        "Never invent feedback",
        "local landing",
    ] {
        assert!(section.contains(check), "missing {check} in {rule}");
    }
    assert!(!cards.contains("keep the chat confirmation"));
    assert!(!cards.contains("Never infer approval from a wake or free text"));
    assert!(!cards.contains("the yes or no still comes in the chat"));
    assert!(!cards.contains("then replace it with your own card"));
}

#[test]
fn direct_filing_in_the_shared_personal_skill() {
    let add = read(&root().join("claude-plugin/skills/add-goals/SKILL.md"));
    for rule in [
        "scripts/file-issue.py direct github.com/OWNER/REPO",
        "scripts/file-issue.py file github.com/OWNER/REPO",
        "Could you log a bug here",
        "Should we file this?",
        "Queue the fix",
        "File and fix",
        "Filing alone",
        "stricter",
        "Repeat triage if anything changed",
    ] {
        assert!(add.contains(rule), "{rule}");
    }
}

#[test]
fn every_personal_skill_returns_to_the_card_rules_at_a_decision() {
    let skills = root().join("claude-plugin/skills");
    for name in ["add-goals", "give-feedback", "learn", "operate", "setup"] {
        let dir = skills.join(name);
        let text = read(&dir.join("SKILL.md"));
        let before = text
            .split_once("## Before you begin")
            .unwrap()
            .1
            .split("\n## ")
            .next()
            .unwrap();
        for rule in [
            "Before asking for a decision",
            "switch skills",
            "resume",
            "before a goal exists",
            "(../operate/cards.md)",
        ] {
            assert!(before.contains(rule), "{name} lacks {rule}");
        }
        assert!(dir.join("../operate/cards.md").is_file());
    }
}

#[test]
fn filing_and_starting_work_are_separate_decisions_across_a_handoff() {
    let cards = read(&root().join("claude-plugin/skills/operate/cards.md"));
    for rule in [
        "Filing an issue and starting work",
        "design",
        "setup",
        "release",
        "already authorized",
        "progress updates",
        "Reuse the matching card",
        "after a handoff",
        "resume the requested work",
        "another channel",
        "If the card fails",
        "refused write or close",
        "Do not ask twice",
        "by title only",
        "pefleet card NAME FILE",
        "pefleet card --state NAME",
        "Never create a queue",
    ] {
        assert!(cards.contains(rule), "missing {rule}");
    }
    assert!(!cards.contains("put the whole report into the chat too"));
    let feedback = read(&root().join("claude-plugin/skills/give-feedback/SKILL.md"));
    assert!(feedback.contains("Only their direct yes in chat to that exact draft"));
    let setup = read(&root().join("claude-plugin/skills/setup/SKILL.md"));
    assert!(setup.contains("only to the change named in that question"));
}

#[test]
fn user_outcome_survives_handoff_and_limits_issue_review() {
    let skills = root().join("claude-plugin/skills");
    for (file, checks) in [
        (
            "add-goals/SKILL.md",
            ["observable result", "target environment", "local check"],
        ),
        (
            "add-goals/planned.md",
            ["target evidence", "investigate", "covered"],
        ),
        (
            "operate/SKILL.md",
            ["completion reports", "cards.md", "takeover"],
        ),
        (
            "operate/cards.md",
            ["target environment", "notes.md", "blocker"],
        ),
        (
            "operate/gate.md",
            [
                "pending, never recommend or use `--whole-issue`",
                "before acting on a reply",
                "needed to demonstrate continued operation",
            ],
        ),
    ] {
        let text = read(&skills.join(file));
        for check in checks {
            assert!(text.contains(check), "{file} lacks {check}");
        }
    }
}
