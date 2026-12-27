//! The extensions that come with pefleet. Each has a small file in `extensions/`, which pefleet finds and starts, and which
//! starts this program with its name. `docs/ARCHITECTURE.md` says what belongs where, and
//! `crates/pefleet/tests/parts/layers.rs` checks it.
#![cfg_attr(not(test), warn(clippy::unwrap_used))]

mod answer;
mod card;
mod changes;
mod crit;
mod follow;
mod gate;
mod git;
mod github;
mod grep;
mod issue;
mod jq;
mod json;
mod land;
mod linear;
mod private_history;
mod review;
mod run;
mod slack;
mod split;
mod state;
mod suite;
mod time;
mod tracker;
mod trunk;
mod tuicr;
mod world;

use std::io::{self, Write};
use std::process::ExitCode;

use answer::{Answer, End};
use github::{
    answers, ask_again, ci, comments, conflicts, covers, merge, merge_stack, mergeable,
    open_comments, pr, proposal, release_receipt, screenshots, unpushed,
};
use world::{Setting, World};

/// One extension, with what its small file says about it too
struct Extension {
    name: &'static str,
    /// Programs that not everybody has
    needs: &'static [&'static str],
    changes: Option<&'static str>,
    settings: &'static [Setting],
    run: fn(&World) -> Result<Answer, End>,
}

/// In the order of their names
const EXTENSIONS: &[Extension] = &[
    Extension {
        name: "changes/list",
        needs: &[],
        changes: None,
        settings: &[],
        run: changes::list,
    },
    Extension {
        name: "changes/private-history",
        needs: &["git"],
        changes: None,
        settings: &[private_history::FILE],
        run: private_history::check,
    },
    Extension {
        name: "changes/protected",
        needs: &[],
        changes: None,
        settings: &[changes::PROTECTED],
        run: changes::protected,
    },
    Extension {
        name: "follow/github",
        needs: &["gh"],
        changes: None,
        settings: &[],
        run: follow::look,
    },
    Extension {
        name: "gate/docs",
        needs: &[],
        changes: None,
        settings: gate::SETTINGS_OF_DOCS,
        run: gate::docs,
    },
    Extension {
        name: "gate/small",
        needs: &[],
        changes: None,
        settings: gate::SETTINGS_OF_SMALL,
        run: gate::small,
    },
    Extension {
        name: "github/answers",
        needs: &["gh", "pefleet>=0.14"],
        changes: Some(answers::CHANGES),
        settings: &[],
        run: answers::run,
    },
    Extension {
        name: "github/ask-again",
        needs: &["gh"],
        changes: Some(ask_again::CHANGES),
        settings: ask_again::SETTINGS,
        run: ask_again::run,
    },
    Extension {
        name: "github/ci",
        needs: &["gh"],
        changes: None,
        settings: ci::SETTINGS,
        run: ci::run,
    },
    Extension {
        name: "github/comments",
        needs: &["gh", "pefleet>=0.14"],
        changes: Some(comments::CHANGES),
        settings: comments::SETTINGS,
        run: comments::run,
    },
    Extension {
        name: "github/conflicts",
        needs: &["gh"],
        changes: None,
        settings: conflicts::SETTINGS,
        run: conflicts::run,
    },
    Extension {
        name: "github/covers",
        needs: &[],
        changes: None,
        settings: &[],
        run: covers::run,
    },
    Extension {
        name: "github/merge",
        needs: &["gh"],
        changes: Some(merge::CHANGES),
        settings: merge::SETTINGS,
        run: merge::run,
    },
    Extension {
        name: "github/merge-stack",
        needs: &["gh"],
        changes: Some("asks a person and merges approved pull requests on GitHub"),
        settings: merge_stack::SETTINGS,
        run: merge_stack::run,
    },
    Extension {
        name: "github/mergeable",
        needs: &["gh"],
        changes: None,
        settings: mergeable::SETTINGS,
        run: mergeable::run,
    },
    Extension {
        name: "github/open-comments",
        needs: &["gh"],
        changes: None,
        settings: open_comments::SETTINGS,
        run: open_comments::run,
    },
    Extension {
        name: "github/pr",
        needs: &["gh"],
        changes: Some(pr::CHANGES),
        settings: pr::SETTINGS,
        run: pr::run,
    },
    Extension {
        name: "github/project-close",
        needs: &["gh", "git"],
        changes: Some("closes one reviewed issue"),
        settings: tracker::SETTINGS,
        run: github::project_close::run,
    },
    Extension {
        name: "github/project-status",
        needs: &["gh"],
        changes: Some("updates one existing Project status"),
        settings: tracker::SETTINGS,
        run: github::project_status::run,
    },
    Extension {
        name: "github/proposal",
        needs: &["gh", "pefleet>=0.14"],
        changes: Some(proposal::CHANGES),
        settings: &[],
        run: proposal::run,
    },
    Extension {
        name: "github/release-receipt",
        needs: &["gh", "git"],
        changes: Some("posts a release comment and can close the issue with separate approval"),
        settings: &[],
        run: release_receipt::run,
    },
    Extension {
        name: "github/screenshots",
        needs: &["gh"],
        changes: None,
        settings: screenshots::SETTINGS,
        run: screenshots::run,
    },
    Extension {
        name: "github/unpushed",
        needs: &[],
        changes: None,
        settings: &[],
        run: unpushed::run,
    },
    Extension {
        name: "issue/form",
        needs: &[],
        changes: None,
        settings: &[],
        run: issue::form,
    },
    Extension {
        name: "review/crit",
        needs: &["crit"],
        changes: None,
        settings: &[],
        run: crit::run,
    },
    Extension {
        name: "review/ran",
        needs: &[],
        changes: None,
        settings: review::SETTINGS,
        run: review::ran,
    },
    Extension {
        name: "review/tuicr",
        needs: &["tuicr"],
        changes: None,
        settings: &[],
        run: tuicr::run,
    },
    Extension {
        name: "slack/mentions",
        needs: &["node"],
        changes: Some("asks privately and adds a checked issue only after approval"),
        settings: &[],
        run: slack::run,
    },
    Extension {
        name: "split/check",
        needs: &[],
        changes: None,
        settings: &[],
        run: split::check,
    },
    Extension {
        name: "split/parts",
        needs: &[],
        changes: None,
        settings: &[],
        run: split::parts,
    },
    Extension {
        name: "split/size",
        needs: &[],
        changes: None,
        settings: split::SIZE_SETTINGS,
        run: split::size,
    },
    Extension {
        name: "suite/ran",
        needs: &[],
        changes: None,
        settings: &[],
        run: suite::ran,
    },
    Extension {
        name: "tracker/github",
        needs: &["gh"],
        changes: None,
        settings: tracker::SETTINGS,
        run: tracker::run,
    },
    Extension {
        name: "tracker/linear",
        needs: &["curl"],
        changes: None,
        settings: linear::SETTINGS,
        run: linear::run,
    },
    Extension {
        name: "trunk/land",
        needs: &[],
        changes: Some("moves the trunk forward"),
        settings: &[],
        run: land::run,
    },
    Extension {
        name: "trunk/merged",
        needs: &[],
        changes: None,
        settings: &[],
        run: trunk::merged,
    },
];

fn main() -> ExitCode {
    let name = std::env::args_os().nth(1).unwrap_or_default();
    let name = name.to_string_lossy();
    if name == "--version" {
        let version = env!("CARGO_PKG_VERSION");
        return say(0, format!("pefleet-extensions {version}").as_bytes());
    }
    match ask(&name) {
        Ok(Answer::Fine) => ExitCode::SUCCESS,
        Ok(Answer::Says(text)) => say(0, &text),
        Ok(Answer::FixBytes(text)) => say(10, &text),
        Ok(Answer::Fix(text)) => say(10, text.as_bytes()),
        Ok(Answer::Partly(text, why)) => {
            note(&why);
            say(0, &text)
        }
        Err(End::Person(text)) => say(20, &text),
        Ok(Answer::LaterBytes(text)) => say(30, &text),
        Err(End::Later(text)) => say(30, text.as_bytes()),
        Err(End::Unanswered(why)) => {
            note(&why);
            ExitCode::from(30)
        }
        Err(End::No) => ExitCode::FAILURE,
        Err(End::Broken(why)) => {
            // If nobody can hear it, the exit code still says it.
            let _ = writeln!(io::stderr(), "{why}");
            ExitCode::FAILURE
        }
    }
}

fn ask(name: &str) -> Result<Answer, End> {
    let extension = EXTENSIONS.iter().find(|one| one.name == name);
    let unknown = || End::Broken(format!("pefleet-extensions has no extension {name:?}"));
    let extension = extension.ok_or_else(unknown)?;
    let world = World {
        needs: extension.needs,
        changes: extension.changes,
        settings: extension.settings,
    };
    (extension.run)(&world)
}

/// Tell the standard error. If nobody hears it, the answer stays the same.
fn note(text: &str) {
    let _ = io::stderr().write_all(text.as_bytes());
}

/// Print the message and end with this code. A message that does not arrive is no answer.
fn say(code: u8, text: &[u8]) -> ExitCode {
    match io::stdout().write_all(&[text, b"\n"].concat()) {
        Ok(()) => code.into(),
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;

    /// pefleet, `doctor` and people read the small files, and never ask this program.
    #[test]
    fn the_small_files_say_the_same_as_the_program() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extensions");
        let mut small = Vec::new();
        for kind in fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
        {
            for file in fs::read_dir(kind).into_iter().flatten() {
                let file = file.unwrap().path();
                let text = fs::read_to_string(&file).unwrap_or_default();
                if text.contains("/extensions/start\"") {
                    let name = file.strip_prefix(&dir).unwrap().to_str().unwrap();
                    small.push((name.to_string(), text));
                }
            }
        }
        small.sort();
        let expected = EXTENSIONS.iter().map(|one| one.name);
        let names: Vec<_> = small.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, expected.collect::<Vec<_>>(), "in this order");

        for ((name, text), extension) in small.iter().zip(EXTENSIONS) {
            let lines: Vec<&str> = text.lines().collect();
            let after = |start: &str| -> Vec<&str> {
                let found = lines.iter().filter_map(|line| line.strip_prefix(start));
                found.collect()
            };
            assert_eq!(lines[0], "#!/bin/sh", "{name}");
            let needs = match extension.needs {
                [] => vec![],
                needs => vec![needs.join(" ")],
            };
            assert_eq!(after("# pefleet-needs: "), needs, "{name}");
            let changes: Vec<&str> = extension.changes.into_iter().collect();
            assert_eq!(after("# pefleet-changes: "), changes, "{name}");
            let settings = after("#   PEFLEET_").into_iter();
            let settings = settings.map(|rest| rest.split(' ').next().unwrap());
            let settings: Vec<_> = settings.map(|name| format!("PEFLEET_{name}")).collect();
            let expected = extension.settings.iter().map(|(name, _)| *name);
            assert_eq!(settings, expected.collect::<Vec<_>>(), "{name}");
            for (setting, default) in extension.settings {
                if default.is_empty() {
                    continue;
                }
                let said = format!("(default: {default})");
                assert!(text.contains(&said), "{name}: {setting} {said}");
            }
            let code = lines.iter().filter(|line| !line.starts_with('#'));
            let start = format!(
                "exec \"${{PEFLEET_DIR:-$(dirname \"$0\")/../..}}/extensions/start\" {name} \"$@\""
            );
            assert_eq!(code.collect::<Vec<_>>(), [&start], "{name}");
            // Whoever looks for the logic finds it.
            let [source] = after("# It is written in Rust: ")[..] else {
                panic!("{name} does not say where its source is");
            };
            assert!(dir.join("..").join(source).is_file(), "{name}: {source}");
        }
    }
}
