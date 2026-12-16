//! The changelog: `packaging/collect.sh`, which makes the section of a version out of the files in `changelog.d`,
//! `packaging/next-version.sh`, which finds the number of that version in them, and `packaging/prepare.sh`, which
//! does all that a version changes in the working tree.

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

/// Like `scene`, with a workspace that has this version and one crate without dependencies
fn workspace(version: &str, unreleased: &str, files: &[(&str, &str)]) -> Temp {
    let dir = scene(unreleased, files);
    for script in ["packaging/next-version.sh", "packaging/prepare.sh"] {
        fs::copy(root().join(script), dir.join(script)).unwrap();
    }
    write(&dir.join("Cargo.toml"), &cargo_toml(version));
    write(&dir.join("Cargo.lock"), &cargo_lock(version));
    write(
        &dir.join("one/Cargo.toml"),
        "[package]\nname = \"one\"\nversion.workspace = true\nedition = \"2024\"\n",
    );
    write(&dir.join("one/src/lib.rs"), "");
    dir
}

/// With another version before and after the one that counts
fn cargo_toml(version: &str) -> String {
    format!(
        "[workspace]\nresolver = \"3\"\nmembers = [\"one\"]\n\n[workspace.metadata.a]\nversion = \"7.7.7\"\n\n\
         # The one place\n[workspace.package]\nversion = \"{version}\"\n\n[workspace.metadata.b]\nversion = \"8.8.8\"\n"
    )
}

fn cargo_lock(version: &str) -> String {
    format!(
        "# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n\
         [[package]]\nname = \"one\"\nversion = \"{version}\"\n"
    )
}

/// The exit code of `next-version.sh`, what it printed, and what it complained about
fn next(dir: &Temp, words: &[&str]) -> (i32, String, String) {
    let mut command = Command::new("bash");
    let command = command.arg(dir.join("packaging/next-version.sh"));
    let output = command.args(words).output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    let code = output.status.code().unwrap();
    (code, text(output.stdout), text(output.stderr))
}

const DO: &str = "### What you have to do\n\n- Look.\n";
const ADDED: &str = "### Added\n\n- A.\n";
const CHANGED: &str = "### Changed\n\n- C.\n";
const FIXED: &str = "### Fixed\n\n- F.\n";

#[test]
fn the_headings_say_which_number_goes_up() {
    let all = [DO, ADDED, CHANGED, FIXED].join("\n");
    let windows = FIXED.replace('\n', "\r\n");
    for (before, text, after) in [
        ("0.13.2", DO, "0.14.0"),
        ("0.13.2", ADDED, "0.14.0"),
        ("0.13.2", CHANGED, "0.14.0"),
        ("0.13.2", FIXED, "0.13.3"),
        ("0.13.2", &all, "0.14.0"),
        ("0.13.2", &windows, "0.13.3"),
        // A heading without a point is not in the section either
        ("0.13.2", "### Added\n\n### Fixed\n\n- F.\n", "0.13.3"),
        // The text of a point is no heading
        (
            "0.13.2",
            "### Fixed\n\n- F.\n\n  ### Added\n  - G.\n",
            "0.13.3",
        ),
        // Numbers and not digits, and never 1.0
        ("0.9.0", ADDED, "0.10.0"),
        ("0.9.9", FIXED, "0.9.10"),
        ("0.99.0", DO, "0.100.0"),
        ("1.2.3", ADDED, "1.3.0"),
    ] {
        let dir = workspace(before, "", &[("a.md", text)]);
        let expected = (0, format!("{after}\n"), String::new());
        assert_eq!(next(&dir, &[]), expected, "{before}: {text}");
        assert_eq!(read(&dir.join("CHANGELOG.md")), format!("{TOP}{OLD}"));
        assert_eq!(read(&dir.join("changelog.d/a.md")), text);
    }
}

#[test]
fn every_file_and_unreleased_count_for_the_number() {
    let files = [("a.md", ADDED), ("b.md", FIXED)];
    assert_eq!(next(&workspace("0.1.0", "", &files), &[]).1, "0.2.0\n");
    // The version that is out has something under "Added", which does not count
    let fixed = format!("## Unreleased\n\n{FIXED}\n");
    assert_eq!(next(&workspace("0.1.0", &fixed, &[]), &[]).1, "0.1.1\n");
    let added = format!("## Unreleased\n\n{ADDED}\n");
    let dir = workspace("0.1.0", &added, &[("b.md", FIXED)]);
    assert_eq!(next(&dir, &[]).1, "0.2.0\n");
}

#[test]
fn without_anything_new_there_is_no_next_version() {
    for unreleased in ["", "## Unreleased\n\n", "## Unreleased\n\n### Added\n\n"] {
        let dir = workspace("0.1.0", unreleased, &[]);
        for words in [&[][..], &["--why"]] {
            let (code, printed, said) = next(&dir, words);
            assert_eq!((code, printed.as_str()), (10, ""), "{said}");
            assert!(said.contains("nothing has changed since 0.1.0"), "{said}");
        }
    }
}

#[test]
fn without_the_right_form_there_is_no_next_version() {
    for (version, text, why) in [
        ("0.1.0", "### Removed\n\n- A.\n", "the headings are"),
        ("0.1.0", "- A.\n", "a heading has to come first"),
        ("0.1.0-rc.1", ADDED, "no version like 1.2.3"),
        ("0.1", ADDED, "no version like 1.2.3"),
        ("0.08.0", ADDED, "no version like 1.2.3"),
    ] {
        let dir = workspace(version, "", &[("a.md", text)]);
        for words in [&[][..], &["--why"]] {
            let (code, printed, said) = next(&dir, words);
            assert_eq!((code, printed.as_str()), (1, ""), "{said}");
            assert!(said.contains(why), "{why}: {said}");
        }
    }
    let dir = workspace("0.1.0", "", &[("a.md", ADDED)]);
    assert_eq!(next(&dir, &["--wy"]).0, 2);
}

#[test]
fn why_is_the_section_with_what_a_person_has_to_do() {
    let old = "## Unreleased\n\n### What you have to do\n\n- First.\n\n";
    let a = "### What you have to do\n\n- Second.\n\n  It goes on.\n\n### Fixed\n\n- F.\n";
    let dir = workspace("0.1.0", old, &[("a.md", a), ("b.md", ADDED)]);
    let section = "### What you have to do\n\n- First.\n- Second.\n\n  It goes on.\n";
    assert_eq!(
        next(&dir, &["--why"]),
        (0, section.to_owned(), String::new())
    );
    // The same as in the version
    assert!(run(&dir, "collect.sh", "0.2.0").0);
    let version = run(&dir, "changelog.sh", "0.2.0").1;
    assert!(version.starts_with(section), "{version}");

    let dir = workspace("0.1.0", "", &[("b.md", ADDED)]);
    assert_eq!(next(&dir, &["--why"]), (0, String::new(), String::new()));
}

#[test]
fn a_version_is_prepared_as_a_whole() {
    for (old, new) in [
        ("0.9.0", "0.10.0"),
        // A later number may be lower than before
        ("0.9.5", "0.10.0"),
        ("0.9.5", "1.0.0"),
    ] {
        let dir = workspace(old, "", &[("a.md", ADDED)]);
        let (good, said) = run(&dir, "prepare.sh", new);
        assert!(good, "{old}: {said}");
        assert_eq!(read(&dir.join("Cargo.toml")), cargo_toml(new));
        assert_eq!(read(&dir.join("Cargo.lock")), cargo_lock(new));
        assert_eq!(run(&dir, "changelog.sh", new), (true, ADDED.into()));
        assert!(!dir.join("changelog.d/a.md").exists());
    }
}

#[test]
fn a_version_that_cannot_be_prepared_changes_nothing() {
    let wrong = "### Removed\n\n- A.\n";
    for (old, version, text, member, why) in [
        ("0.9.0", "0.10.0", wrong, "one", "the headings are"),
        // Only the last step notices this
        (
            "0.1.0",
            "0.1.0",
            ADDED,
            "one",
            "a section \"## 0.1.0\" already",
        ),
        // cargo fails
        ("0.9.0", "0.10.0", ADDED, "two", "two"),
        ("0.9.0", "v0.10.0", ADDED, "one", "without v"),
        (
            "0.9.0",
            "0.8.10",
            ADDED,
            "one",
            "0.8.10 is lower than 0.9.0",
        ),
    ] {
        let dir = workspace(old, "", &[("a.md", text)]);
        let toml = cargo_toml(old).replace("\"one\"", &format!("\"{member}\""));
        write(&dir.join("Cargo.toml"), &toml);
        let (good, said) = run(&dir, "prepare.sh", version);
        assert!(!good && said.contains(why), "{why}: {said}");
        assert_eq!(read(&dir.join("Cargo.toml")), toml);
        assert_eq!(read(&dir.join("Cargo.lock")), cargo_lock(old));
        assert_eq!(read(&dir.join("CHANGELOG.md")), format!("{TOP}{OLD}"));
        assert_eq!(read(&dir.join("changelog.d/a.md")), text);
    }
}

/// `docs/TERMINALS.md` with these rows in its table
fn terminals(rows: &[&str]) -> String {
    let rows = rows.join("\n");
    format!(
        "| | Herdr | tmux |\n|---|---|---|\n| tmux 1.0 | a | b |\n\n\
         | Terminal | Claude Code | pefleet | System | Day |\n|---|---|---|---|---|\n{rows}\n\nMore about tmux.\n"
    )
}

const HERDR: &str = "| Herdr 0.9.5 | 2.1.347 | 0.8.0 | macOS | 2026-01-01 |";
const TMUX: &str = "| tmux 3.8a | 2.1.347 | 0.8.0 | macOS | 2026-01-01 |";
const ORCA: &str = "| Orca | not run yet | | | |";

/// Like `run`, for `prepare.sh` with a file that has these rows
fn prepare(dir: &Temp, version: &str, rows: &str) -> (bool, String) {
    write(&dir.join("rows.txt"), rows);
    let mut command = Command::new("bash");
    let command = command.args(["packaging/prepare.sh", version, "rows.txt"]);
    let output = command.current_dir(&**dir).output().unwrap();
    let said = [output.stdout, output.stderr].concat();
    (output.status.success(), String::from_utf8(said).unwrap())
}

/// The runs were made before the number went up. Claude Code could have the same one.
#[test]
fn rows_of_real_runs_take_the_place_of_the_old_ones() {
    let dir = workspace("0.9.0", "", &[("a.md", ADDED)]);
    let page = dir.join("docs/TERMINALS.md");
    write(&page, &terminals(&[HERDR, TMUX, ORCA]));
    let rows = "| tmux 3.9 | 0.9.0 | 0.9.0 | macOS | 2026-02-02 |\n\n| Orca 1.4.309 | 2.1.348 | 0.9.0 | Linux | 2026-02-02 |";
    // GitHub gives the newest one first.
    let rows = format!("{rows}\n| tmux 3.8b | 2.1.348 | 0.9.0 | macOS | 2026-02-01 |\n");
    let (good, said) = prepare(&dir, "0.10.0", &rows);
    assert!(good && said.matches("Left out").count() == 1, "{said}");
    let tmux = "| tmux 3.9 | 0.9.0 | 0.10.0 | macOS | 2026-02-02 |";
    let orca = "| Orca 1.4.309 | 2.1.348 | 0.10.0 | Linux | 2026-02-02 |";
    assert_eq!(read(&page), terminals(&[HERDR, tmux, orca]));
}

/// Whoever can set a status could write anything into the document otherwise. It does not hold up a release.
#[test]
fn a_row_in_another_form_is_left_out() {
    let good = "| tmux 3.9 | 2.1.348 | 0.9.0 | macOS | 2026-02-02 |";
    for wrong in [
        "All is well",
        &good.replace("3.9", "[3.9](https://example.com)"),
        &good.replace("0.9.0", "0.8.0"),
        &good.replace("0.9.0", "0x9.0"),
        &good.replace("tmux", "screen"),
        &good.replace("macOS", "macOS 27"),
        &format!("{good} more"),
        &format!(" {good}"),
        &format!("{good}\r"),
        // There is no row for it
        &good.replace("tmux", "Rex"),
    ] {
        let dir = workspace("0.9.0", "", &[("a.md", ADDED)]);
        let page = dir.join("docs/TERMINALS.md");
        let before = terminals(&[HERDR, TMUX, ORCA]);
        write(&page, &before);
        let (good, said) = prepare(&dir, "0.10.0", wrong);
        assert!(good && said.contains("Left out"), "{wrong}: {said}");
        assert_eq!(read(&page), before, "{wrong}");
        assert_eq!(read(&dir.join("Cargo.toml")), cargo_toml("0.10.0"));
    }
    // Without any, the page is not needed.
    let dir = workspace("0.9.0", "", &[("a.md", ADDED)]);
    let (good, said) = prepare(&dir, "0.10.0", "");
    assert!(good, "{said}");
}

#[test]
fn a_failure_after_the_files_are_collected_brings_them_back() {
    let dir = workspace("0.9.0", "", &[("a.md", ADDED), ("b.md", FIXED)]);
    let page = dir.join("docs/TERMINALS.md");
    write(&page, &terminals(&[TMUX]));
    let collect = dir.join("packaging/collect.sh");
    let script = read(&collect)
        + "[ ! -e changelog.d/a.md ] && grep -q 'tmux 3.9' docs/TERMINALS.md && echo collected >&2\nexit 1\n";
    write(&collect, &script);
    let row = "| tmux 3.9 | 2.1.348 | 0.9.0 | macOS | 2026-02-02 |";
    let (good, said) = prepare(&dir, "0.10.0", row);
    assert!(!good && said.contains("collected"), "{said}");
    assert_eq!(read(&page), terminals(&[TMUX]));
    assert!(said.contains("are as before"), "{said}");
    assert_eq!(read(&dir.join("Cargo.toml")), cargo_toml("0.9.0"));
    assert_eq!(read(&dir.join("Cargo.lock")), cargo_lock("0.9.0"));
    assert_eq!(read(&dir.join("CHANGELOG.md")), format!("{TOP}{OLD}"));
    assert_eq!(read(&dir.join("changelog.d/a.md")), ADDED);
    assert_eq!(read(&dir.join("changelog.d/b.md")), FIXED);
}
