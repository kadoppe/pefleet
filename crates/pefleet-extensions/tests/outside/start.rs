//! `extensions/start`, which finds this program, and what the program itself does with a name

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;

use crate::scene::{Said, Temp, command, program, root};

/// Directories with the small file and `start` in them, and a stand-in for the program that shows what it gets
struct Place {
    dir: Temp,
}

impl Place {
    fn new() -> Self {
        let dir = Temp::new();
        fs::create_dir_all(dir.join("shipped/extensions/github")).unwrap();
        for name in ["start", "github/conflicts"] {
            let from = root().join("extensions").join(name);
            let to = dir.join("shipped/extensions").join(name);
            // Another process copies it. On Linux, a file that is open for writing cannot be run, and the programs that other
            // tests start could inherit it.
            let copied = Command::new("cp").args([from, to]).status();
            assert!(copied.unwrap().success());
        }
        Place { dir }
    }

    /// Put the stand-in into this directory.
    fn program_in(&self, dir: &str) {
        let dir = self.dir.join(dir);
        fs::create_dir_all(&dir).unwrap();
        let text = "#!/bin/sh\necho \"$0\"; for word; do echo \"<$word>\"; done; cat; exit 7\n";
        let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
        let file = dir.join("pefleet-extensions");
        let mut sh = Command::new("sh");
        sh.args(["-c", write, "sh", text]).arg(file);
        assert!(sh.status().unwrap().success());
    }

    fn small_file(&self) -> Command {
        let mut command = command(self.dir.join("shipped/extensions/github/conflicts"));
        command.current_dir(self.dir.join("shipped"));
        command
    }

    /// The program in this directory was started, and got everything.
    #[track_caller]
    fn finds(&self, command: &mut Command, dir: &str) {
        let input = self.dir.join("input");
        fs::write(&input, "the input\n").unwrap();
        command
            .args(["a b", ""])
            .stdin(fs::File::open(input).unwrap());
        let said = Said::of(command);
        let mut lines = said.out.lines();
        let found = Path::new(lines.next().unwrap_or(&said.err)).canonicalize();
        let expected = self.dir.join(dir).join("pefleet-extensions");
        assert_eq!(found.unwrap(), expected.canonicalize().unwrap());
        let rest: Vec<_> = lines.collect();
        assert_eq!(rest, ["<github/conflicts>", "<a b>", "<>", "the input"]);
        assert_eq!(said.code, Some(7));
    }

    #[track_caller]
    fn finds_nothing(&self, command: &mut Command) {
        let said = Said::of(command).answers(1, "pefleet-extensions is missing");
        for words in [
            "behind github/conflicts",
            "Install pefleet again",
            "cargo build",
        ] {
            assert!(said.err.contains(words), "{}", said.err);
        }
    }
}

#[test]
fn a_package_has_the_program_beside_its_files() {
    let place = Place::new();
    place.program_in("shipped/extensions");
    // By hand, without any variable
    place.finds(&mut place.small_file(), "shipped/extensions");
    // Another one beside pefleet does not count.
    place.program_in("build");
    let mut command = place.small_file();
    command
        .env("PEFLEET_DIR", place.dir.join("shipped"))
        .env("PEFLEET_PROGRAM", place.dir.join("build/pefleet"));
    place.finds(&mut command, "shipped/extensions");
}

#[test]
fn a_copy_of_the_small_file_goes_on_working() {
    let place = Place::new();
    place.program_in("shipped/extensions");
    fs::create_dir_all(place.dir.join("home/extensions/github")).unwrap();
    let copy = place.dir.join("home/extensions/github/conflicts");
    let small = place.dir.join("shipped/extensions/github/conflicts");
    let copied = Command::new("cp").args([&small, &copy]).status();
    assert!(copied.unwrap().success());
    let mut command = command(copy);
    command.env("PEFLEET_DIR", place.dir.join("shipped"));
    place.finds(&mut command, "shipped/extensions");
}

#[test]
fn a_build_has_the_program_beside_pefleet() {
    let place = Place::new();
    place.program_in("build");
    let with = |pefleet: &str| {
        let mut command = place.small_file();
        command.env("PEFLEET_PROGRAM", place.dir.join(pefleet));
        command
    };
    place.finds(&mut with("build/pefleet"), "build");
    // Through a link to a link, one of them relative
    for dir in ["bin", "other"] {
        fs::create_dir(place.dir.join(dir)).unwrap();
    }
    symlink(
        place.dir.join("build/pefleet"),
        place.dir.join("other/pefleet"),
    )
    .unwrap();
    symlink("../other/pefleet", place.dir.join("bin/pefleet")).unwrap();
    place.finds(&mut with("bin/pefleet"), "build");
}

#[test]
fn without_the_program_an_extension_is_broken() {
    let place = Place::new();
    place.finds_nothing(&mut place.small_file());
    let mut command = place.small_file();
    command.env("PEFLEET_PROGRAM", place.dir.join("build/pefleet"));
    place.finds_nothing(&mut command);
    // Links in a circle
    symlink("there", place.dir.join("here")).unwrap();
    symlink("here", place.dir.join("there")).unwrap();
    let mut command = place.small_file();
    command.env("PEFLEET_PROGRAM", place.dir.join("here"));
    place.finds_nothing(&mut command);
    // It is there and cannot be run.
    place.program_in("shipped/extensions");
    let file = place.dir.join("shipped/extensions/pefleet-extensions");
    fs::set_permissions(file, fs::Permissions::from_mode(0o644)).unwrap();
    place.finds_nothing(&mut place.small_file());
}

/// The extension runs in the worktree, so a program there is the worker's.
#[test]
fn a_program_in_the_worktree_is_not_taken_for_ours() {
    let place = Place::new();
    place.program_in("shipped");
    place.program_in("shipped/target/debug");
    for pefleet in ["pefleet", "./pefleet", "target/debug/pefleet"] {
        let mut command = place.small_file();
        command.env("PEFLEET_PROGRAM", pefleet);
        place.finds_nothing(&mut command);
    }
}

#[test]
fn the_program_says_its_version_and_refuses_an_unknown_name() {
    let said = Said::of(command(program()).arg("--version")).answers(0, "");
    let expected = format!("pefleet-extensions {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(said.out, expected);
    let mut unknown = command(program());
    Said::of(unknown.arg("github/nothing")).answers(1, "no extension \"github/nothing\"");
    Said::of(&mut command(program())).answers(1, "no extension \"\"");
    // pefleet always sets it, and somebody who tries this by hand may not.
    let mut by_hand = command(program());
    by_hand.arg("github/conflicts");
    Said::of(&mut by_hand).answers(1, "PEFLEET_GOAL_STATE is not set");
    by_hand.env("PEFLEET_GOAL_STATE", "");
    Said::of(&mut by_hand).answers(1, "PEFLEET_GOAL_STATE is not set");
}

#[test]
fn mentions_status_does_not_need_an_installation_or_a_secret() {
    let place = Temp::new();
    let mut c = command(root().join("extensions/slack/mentions"));
    c.env("PEFLEET_PROGRAM", program())
        .env("PEFLEET_SANDBOX", place.join("."))
        .arg("status");
    Said::of(&mut c).answers(0, "disabled");
}
