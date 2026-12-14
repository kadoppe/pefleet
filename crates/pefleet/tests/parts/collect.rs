//! The changelog: `packaging/collect.sh`, which makes the section of a version out of the files in `changelog.d`.

use crate::common;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

use common::{Temp, read, root, write};

const TOP: &str = "# Changelog\n\nWhat users notice.\n\n";
const OLD: &str = "## 0.1.0 - 2026-01-31\n\n### Added\n\n- Everything.\n";

/// A copy of the scripts with a changelog. `unreleased` is what stands between its top and the last version.
fn scene(unreleased: &str, files: &[(&str, &str)]) -> Temp {
    let dir = Temp::new();
    fs::create_dir(dir.join("packaging")).unwrap();
    for script in ["packaging/collect.sh", "packaging/changelog.sh"] {
        fs::copy(root().join(script), dir.join(script)).unwrap();
    }
    write(
        &dir.join("CHANGELOG.md"),
        &format!("{TOP}{unreleased}{OLD}"),
    );
    for (name, text) in files {
        write(&dir.join("changelog.d").join(name), text);
    }
    dir
}

/// Run a script with bash. Gives back whether it succeeded, and all that it said.
fn run(top: &Path, script: &str, word: &str) -> (bool, String) {
    let mut command = Command::new("bash");
    let command = command.arg(top.join("packaging").join(script)).arg(word);
    let output = command.output().unwrap();
    let said = [output.stdout, output.stderr].concat();
    (output.status.success(), String::from_utf8(said).unwrap())
}

/// It refuses, says why, and leaves everything as it was.
fn refuses(dir: &Temp, word: &str, why: &str) {
    let state = || {
        let files = fs::read_dir(dir.join("changelog.d")).into_iter().flatten();
        let mut files: Vec<_> = files.map(|file| file.unwrap().path()).collect();
        files.sort();
        (read(&dir.join("CHANGELOG.md")), files)
    };
    let before = state();
    let (good, said) = run(dir, "collect.sh", word);
    assert!(!good && said.contains(why), "{why}: {said}");
    assert!(said.contains("Nothing was changed"), "{said}");
    assert_eq!(state(), before, "{why}");
}

#[test]
fn the_files_of_this_repository_have_the_right_form() {
    let (good, said) = run(&root(), "collect.sh", "--check");
    assert!(good, "{said}");
}

#[test]
fn files_and_lines_under_unreleased_become_a_version() {
    let old = "## Unreleased\n\n### Fixed\n\n- From an old branch.\n\n### Added\n\n\n";
    let a = "### Fixed\n- Fixed in a.\n\n  It goes on.\n\n  - And deeper.\n\n\n### Added\n\n- Added in a.";
    let b =
        "### What you have to do\r\n\r\n- **Look** at b.\r\n\r\n### Fixed\r\n\r\n- Fixed in b.\r\n";
    let dir = scene(old, &[("b = 1.md", b), ("a.md", a), (".DS_Store", "\0")]);
    let (good, said) = run(&dir, "collect.sh", "0.2.0");
    assert!(good, "{said}");

    let section = "### What you have to do\n\n- **Look** at b.\n\n### Added\n\n- Added in a.\n\n\
        ### Fixed\n\n- From an old branch.\n- Fixed in a.\n\n  It goes on.\n\n  - And deeper.\n- Fixed in b.\n";
    let text = read(&dir.join("CHANGELOG.md"));
    let date = text.split("## 0.2.0 - ").nth(1).unwrap();
    let date = date.lines().next().unwrap();
    assert_eq!(date.len(), "2026-01-31".len(), "{date}");
    let expected = format!("{TOP}## Unreleased\n\n## 0.2.0 - {date}\n\n{section}\n{OLD}");
    assert_eq!(text, expected);
    assert_eq!(
        run(&dir, "changelog.sh", "0.2.0"),
        (true, section.to_string())
    );
    let left: Vec<_> = fs::read_dir(dir.join("changelog.d")).unwrap().collect();
    assert_eq!(left.len(), 1, "{left:?}");

    // Once more, also if it ended before it could remove the files
    refuses(&dir, "0.2.0", "a section \"## 0.2.0\" already");
    write(&dir.join("changelog.d/a.md"), a);
    refuses(&dir, "0.2.0", "a section \"## 0.2.0\" already");
    refuses(&dir, "0.2.0", "If a run ended halfway");
}

#[test]
fn the_heading_unreleased_is_not_needed() {
    let dir = scene("", &[("a.md", "### Added\n\n- A.\n")]);
    let (good, said) = run(&dir, "collect.sh", "0.2.0");
    assert!(good, "{said}");
    let text = read(&dir.join("CHANGELOG.md"));
    assert!(text.starts_with(&format!("{TOP}## 0.2.0 - ")), "{text}");
    assert!(
        text.ends_with(&format!("\n\n### Added\n\n- A.\n\n{OLD}")),
        "{text}"
    );
}

#[test]
fn without_anything_new_there_is_no_version() {
    let dir = scene("## Unreleased\n\n### Added\n\n", &[]);
    refuses(&dir, "0.2.0", "nothing is there");
    let (good, said) = run(&dir, "collect.sh", "--check");
    assert!(good, "{said}");
    let (good, said) = run(&dir, "collect.sh", "v0.2.0");
    assert!(!good && said.contains("without v"), "{said}");
}

#[test]
fn a_wrong_form_is_named_and_changes_nothing() {
    let good = ("a.md", "### Added\n\n- A.\n");
    for (name, text, why) in [
        ("b.md", "", "b.md: it has no line"),
        ("b.md", "### Added\n\n### Fixed\n", "b.md: it has no line"),
        ("b.md", "- B.\n", "b.md:1: a heading has to come first"),
        ("b.md", "### Removed\n\n- B.\n", "b.md:1: the headings are"),
        (
            "b.md",
            "### Added\n\n- B.\n\n## 0.3.0\n",
            "b.md:5: the head",
        ),
        ("b.md", "### Added\n\nB.\n", "b.md:3: a line has to begin"),
        ("b.md", "### Added\n\n- B\nb.\n", "b.md:4: a line has to"),
        ("b.txt", "### Added\n\n- B.\n", "b.txt: not a file"),
        ("b/c.md", "### Added\n\n- B.\n", "changelog.d/b: not a file"),
        ("b.md/c", "", "b.md: not a file that can be read"),
    ] {
        let dir = scene("", &[good, (name, text)]);
        refuses(&dir, "0.2.0", why);
        refuses(&dir, "--check", why);
    }
    let dir = scene("", &[good]);
    symlink("nowhere", dir.join("changelog.d/b.md")).unwrap();
    refuses(&dir, "0.2.0", "b.md: not a file that can be read");
}

#[test]
fn what_a_merge_leaves_behind_is_not_lost() {
    let good = ("a.md", "### Added\n\n- A.\n");
    for (unreleased, why) in [
        ("## Unreleased\n\n- Lost?\n\n", "CHANGELOG.md:7: a heading"),
        (
            "### Added\n\n- B.\n\n",
            "CHANGELOG.md:5: this belongs under",
        ),
        ("## [Unreleased]\n\n- B.\n\n", "CHANGELOG.md:5: neither"),
        (
            "## Unreleased\n\n### Added\n\n- A.\n\n",
            "a.md:3: the same line is in CHANGELOG.md already",
        ),
    ] {
        let dir = scene(unreleased, &[good]);
        refuses(&dir, "0.2.0", why);
        refuses(&dir, "--check", why);
    }
}
