//! The extensions that come with pefleet. Each has a small file in `extensions/`, which pefleet finds and starts, and which
//! starts this program with its name. `docs/ARCHITECTURE.md` says what belongs where, and
//! `crates/pefleet/tests/parts/layers.rs` checks it.
#![cfg_attr(not(test), warn(clippy::unwrap_used))]

mod answer;
mod github;
mod json;
mod run;
mod state;
mod world;

use std::io::{self, Write};
use std::process::ExitCode;

use answer::{Answer, End};
use github::conflicts;
use world::{Setting, World};

/// One extension, with what its small file says about it too
struct Extension {
    name: &'static str,
    /// Programs that not everybody has
    needs: &'static [&'static str],
    settings: &'static [Setting],
    run: fn(&World) -> Result<Answer, End>,
}

const EXTENSIONS: &[Extension] = &[Extension {
    name: "github/conflicts",
    needs: &["gh"],
    settings: conflicts::SETTINGS,
    run: conflicts::run,
}];

fn main() -> ExitCode {
    let name = std::env::args_os().nth(1).unwrap_or_default();
    let name = name.to_string_lossy();
    if name == "--version" {
        let version = env!("CARGO_PKG_VERSION");
        return say(0, &format!("pefleet-extensions {version}"));
    }
    match ask(&name) {
        Ok(Answer::Fine) => ExitCode::SUCCESS,
        Ok(Answer::Fix(text)) => say(10, &text),
        Err(End::Person(text)) => say(20, &text),
        Err(End::Later(text)) => say(30, &text),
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
        settings: extension.settings,
    };
    (extension.run)(&world)
}

/// Print the message and end with this code. A message that does not arrive is no answer.
fn say(code: u8, text: &str) -> ExitCode {
    match io::stdout().write_all(format!("{text}\n").as_bytes()) {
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
            assert_eq!(
                after("# pefleet-needs: "),
                [extension.needs.join(" ")],
                "{name}"
            );
            // None of those that are here changes anything.
            assert!(!text.contains("pefleet-changes:"), "{name}");
            let settings = after("#   PEFLEET_").into_iter();
            let settings = settings.map(|rest| rest.split(' ').next().unwrap());
            let settings: Vec<_> = settings.map(|name| format!("PEFLEET_{name}")).collect();
            let expected = extension.settings.iter().map(|(name, _)| *name);
            assert_eq!(settings, expected.collect::<Vec<_>>(), "{name}");
            for (setting, default) in extension.settings {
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
