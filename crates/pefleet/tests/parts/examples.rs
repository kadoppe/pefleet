//! The commands in `docs/EXAMPLES.md` have nothing that zsh would change or refuse when somebody pastes them, and pefleet
//! takes the goals and files that they make.

use crate::common;

use std::fs;
use std::os::unix::fs::symlink;

use common::{Stage, executable, outcome, read, repository, root, script};
use serde_json::Value;

/// The examples by their titles, each with its blocks of commands
fn examples() -> Vec<(String, Vec<String>)> {
    let page = read(&root().join("docs/EXAMPLES.md"));
    let mut examples: Vec<(String, Vec<String>)> = Vec::new();
    let mut block: Option<&str> = None;
    for line in page.lines() {
        let language = line.trim_start().strip_prefix("```");
        match (block, language) {
            (None, Some(language)) => {
                block = Some(language);
                if language == "bash" {
                    let (_, blocks) = examples.last_mut().expect("an example has a title");
                    blocks.push(String::new());
                }
            }
            (Some(_), Some(_)) => block = None,
            (Some("bash"), None) => {
                let (_, blocks) = examples.last_mut().unwrap();
                *blocks.last_mut().unwrap() += &format!("{line}\n");
            }
            (Some(_), None) => {}
            (None, None) => {
                if let Some(title) = line.strip_prefix("## ") {
                    examples.push((title.into(), vec![]));
                }
            }
        }
    }
    assert!(examples.len() >= 4, "{examples:?}");
    examples
}

/// The commands without what they write into files
fn typed(block: &str) -> Vec<&str> {
    let mut file = false;
    let mut typed = Vec::new();
    for line in block.lines() {
        if file {
            file = line != "END";
        } else {
            file = line.ends_with("<<'END'");
            typed.push(line);
        }
    }
    assert!(!file, "a file has no end: {block}");
    typed
}

/// zsh, the shell of macOS, takes no comments when somebody pastes a command. It looks for `!` in its history, and for
/// files that fit a pattern.
#[test]
fn no_command_has_what_zsh_reads_in_another_way() {
    for (title, blocks) in examples() {
        assert!(!blocks.is_empty(), "{title}");
        for line in blocks.iter().flat_map(|block| typed(block)) {
            assert!(!line.contains(['#', '!', '*', '?']), "{title}: {line}");
        }
    }
}

#[test]
fn every_example_makes_a_queue_that_is_valid() {
    for (title, blocks) in examples() {
        let stage = Stage::outside();
        let repo = stage.dir.join("repo");
        repository(&repo);
        let bin = stage.dir.join("bin");
        fs::create_dir(&bin).unwrap();
        symlink(executable(), bin.join("pefleet")).unwrap();
        script(&bin.join("make"), "#!/bin/sh\necho \"make $*\"");
        let mut path = bin.into_os_string();
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap());

        // Those that add or change goals or write files. The others need workers, and so does the daemon.
        let begin = blocks.iter().filter(|block| {
            let mut typed = typed(block).into_iter();
            let begins = ["pefleet add ", "pefleet change ", "mkdir ", "echo ", "cp "];
            typed.any(|line| begins.iter().any(|begin| line.starts_with(begin)))
        });
        let begin: String = begin.cloned().collect();
        let begin = begin.replace("pefleet start\n", "");
        // A clone of pefleet, for an example whose files are not on the page
        let begin = begin.replace("path/to/pefleet", &format!("'{}'", root().display()));
        assert!(begin.contains("pefleet add "), "{title}");
        let commands = format!("set -e\npefleet init\n{begin}pefleet check\npefleet list\n");

        let mut command = stage.command("bash", "herdr");
        command
            .env("PATH", path)
            .env_remove("PEFLEET_HOME")
            .current_dir(&repo)
            .env("PWD", &repo)
            .args(["-c", &commands]);
        let tried = outcome(&stage, command, "");
        assert_eq!(tried.code, Some(0), "{title}: {}{}", tried.out, tried.err);
        assert!(tried.out.contains("\nOK: "), "{title}: {}", tried.out);
    }
}

/// The page says so, and people copy it. If the shipped pipeline changes, the copy has to follow.
#[test]
fn the_pipeline_on_the_page_is_full_trunk_with_another_gate() {
    let all = examples();
    let mut blocks = all.iter().flat_map(|(_, blocks)| blocks);
    let file = blocks.find_map(|block| {
        let (_, rest) = block.split_once("design-first.json <<'END'\n")?;
        Some(rest.split_once("END\n")?.0)
    });
    let mut steps: Vec<Value> = serde_json::from_str(file.unwrap()).unwrap();
    let gate = steps.remove(2);
    assert_eq!(
        (&gate["name"], &gate["type"]),
        (&"design-review".into(), &"gate".into())
    );
    let shipped = read(&root().join("pipelines/full-trunk.json"));
    let mut shipped: Vec<Value> = serde_json::from_str(&shipped).unwrap();
    let gate = shipped.remove(2);
    assert_eq!(
        (&gate["name"], &gate["only_if_asked"]),
        (&"decisions".into(), &true.into())
    );
    assert_eq!(steps, shipped);
}
