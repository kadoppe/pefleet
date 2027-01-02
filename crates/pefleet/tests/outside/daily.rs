//! The files a rehearsal and a publication must both receive from Release.
use crate::common::{Temp, path, root, write};
use std::fs;
use std::process::Command;

#[test]
fn the_files_must_all_be_from_the_checked_candidate() {
    let temp = Temp::new();
    let commit = "a".repeat(40);
    let checks = temp.join(format!("artifacts/{commit}-checksums"));
    let mut sums = String::new();
    let mut archive = temp.join("unused");
    for (target, arch) in [
        ("aarch64-apple-darwin", ""),
        ("aarch64-unknown-linux-musl", "arm64"),
        ("x86_64-unknown-linux-musl", "amd64"),
    ] {
        let dir = temp.join(format!("artifacts/{commit}-{target}"));
        let mut names = vec![format!("pefleet-1.2.3-{target}.tar.gz")];
        if !arch.is_empty() {
            names.push(format!("pefleet_1.2.3_{arch}.deb"));
        }
        for name in names {
            archive = dir.join(&name);
            write(&archive, "abc");
            sums.push_str(&format!(
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  {name}\n"
            ));
        }
    }
    let mut lines: Vec<_> = sums.lines().collect();
    lines.sort_unstable();
    let sums = lines.join("\n") + "\n";
    let manifest = checks.join("SHA256SUMS");
    write(&manifest, &sums);
    write(&checks.join("notes.md"), "Release");
    let verify = |sha: &str| {
        let out = Command::new(root().join("packaging/verify-release.sh"))
            .current_dir(&*temp)
            .env_clear()
            .env("PATH", path())
            .args(["1.2.3", sha])
            .output()
            .unwrap();
        if temp.join("dist").exists() {
            fs::remove_dir_all(temp.join("dist")).unwrap();
        }
        out.status.success()
    };
    assert!(verify(&commit));
    assert!(!verify(&"b".repeat(40)));
    write(&manifest, sums.lines().next().unwrap());
    assert!(!verify(&commit));
    write(&manifest, &sums);
    write(&archive, "different");
    assert!(!verify(&commit));
    fs::remove_file(archive).unwrap();
    assert!(!verify(&commit));
}

#[test]
fn only_the_tree_generated_from_the_base_can_share_tests() {
    use crate::common::{git_env, repository, run_git};
    let temp = Temp::new();
    let dir = temp.join("source");
    repository(&dir);
    write(
        &dir.join("Cargo.toml"),
        "[workspace.package]\nversion = \"1.0.0\"\n",
    );
    let lock = ["pefleet", "pefleet-extensions", "pefleet-kernel"]
        .map(|name| format!("[[package]]\nname = \"{name}\"\nversion = \"1.0.0\"\n"))
        .join("\n");
    write(&dir.join("Cargo.lock"), &lock);
    write(&dir.join("CHANGELOG.md"), "# Changes\n\n## Unreleased\n\n");
    write(&dir.join("changelog.d/a b.md"), "### Added\n\n- One.\n");
    fs::create_dir(dir.join("packaging")).unwrap();
    fs::copy(
        root().join("packaging/collect.sh"),
        dir.join("packaging/collect.sh"),
    )
    .unwrap();
    let git = |args: &[&str]| run_git(&dir, args);
    git(&["add", "--all"]);
    git(&["commit", "-qm", "base"]);
    let base = git(&["rev-parse", "HEAD"]);
    let expected = Command::new("bash")
        .arg(root().join("packaging/expected-tree.sh"))
        .args([&base, "1.1.0"])
        .current_dir(&dir)
        .env_clear()
        .env("PATH", path())
        .envs(git_env().into_iter().filter_map(|(k, v)| Some((k, v?))))
        .env("RELEASE_DATE", "2026-12-31")
        .output()
        .unwrap();
    assert!(
        expected.status.success(),
        "{}",
        String::from_utf8_lossy(&expected.stderr)
    );
    let tree = String::from_utf8(expected.stdout).unwrap();
    assert!(git(&["status", "--porcelain"]).is_empty());
    write(
        &dir.join("Cargo.toml"),
        "[workspace.package]\nversion = \"1.1.0\"\n",
    );
    write(&dir.join("Cargo.lock"), &lock.replace("1.0.0", "1.1.0"));
    fs::remove_file(dir.join("changelog.d/a b.md")).unwrap();
    write(
        &dir.join("CHANGELOG.md"),
        "# Changes\n\n## Unreleased\n\n## 1.1.0 - 2026-12-31\n\n### Added\n\n- One.\n",
    );
    git(&["add", "--all"]);
    assert_eq!(tree.trim(), git(&["write-tree"]));
    for file in [
        "Cargo.lock",
        "Cargo.toml",
        "CHANGELOG.md",
        "docs/TERMINALS.md",
        "changelog.d/x.md",
    ] {
        write(&dir.join(file), "unexpected");
        git(&["add", file]);
        assert_ne!(tree.trim(), git(&["write-tree"]));
        git(&["read-tree", tree.trim()]);
    }
    git(&["update-index", "--chmod=+x", "Cargo.toml"]);
    assert_ne!(tree.trim(), git(&["write-tree"]));
}

#[test]
fn the_mac_runs_the_version_test_even_on_a_match() {
    use crate::common::{read, script};
    let dir = Temp::new();
    script(
        &dir.join("cargo"),
        r#"#!/bin/bash
echo "$*" >> calls
echo "test start::the_program_says_its_version_and_refuses_an_unknown_name ... ok"
for i in 1 2 3 4 5 6; do echo "test start::case$i ... ok"; done
case "$FAIL" in
  101|130) case "$*" in *"-p pefleet --test outside"*) exit "$FAIL" ;; esac; exit 0 ;;
esac
exit "$FAIL""#,
    );
    let run = |part: &str, fail: &str| {
        write(&dir.join("calls"), "");
        let result = Command::new("bash")
            .arg(root().join("packaging/mac-tests.sh"))
            .arg(part)
            .env_clear()
            .env("FAIL", fail)
            .env(
                "PATH",
                format!("{}:{}", dir.display(), path().to_str().unwrap()),
            )
            .current_dir(&*dir)
            .output()
            .unwrap();
        assert_eq!(
            result.status.success(),
            fail == "0",
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let calls = read(&dir.join("calls"));
        assert!(
            calls
                .lines()
                .all(|l| l.contains("--locked") && l.contains("--target aarch64-apple-darwin"))
        );
        calls
    };
    let first = run("candidate-outside", "0");
    assert!(first.contains("build --locked"));
    assert!(first.contains("-p pefleet-extensions"));
    assert!(first.contains("-p pefleet --test outside"));
    assert!(!first.contains("-p pefleet-extensions --test outside"));
    assert!(run("matched", "0").contains("start::"));
    let missed = run("remaining", "0");
    assert!(missed.contains("--test outside") && !missed.contains("start::"));
    run("remaining", "1");
    run("candidate-outside", "1");
    assert!(run("candidate-outside", "101").contains("-p pefleet-extensions --test outside"));
    assert!(!run("candidate-outside", "130").contains("-p pefleet-extensions --test outside"));
    run("matched", "1");
}

#[test]
fn changing_what_ci_tests_invalidates_the_extension_review() {
    use crate::common::{commit_text, git_env, repository};
    let dir = Temp::new();
    let repo = dir.join("audit");
    repository(&repo);
    commit_text(
        &repo,
        "Cargo.toml",
        "[workspace.package]\nversion = \"1.0.0\"\n",
    );
    commit_text(
        &repo,
        "Cargo.lock",
        "name = \"pefleet\"\nversion = \"1.0.0\"\n",
    );
    let digest = || {
        let result = Command::new(root().join("packaging/mac-inputs.sh"))
            .arg("audit")
            .current_dir(&repo)
            .env_clear()
            .env("PATH", path())
            .envs(git_env().into_iter().filter_map(|(k, v)| Some((k, v?))))
            .output()
            .unwrap();
        assert!(result.status.success());
        result.stdout
    };
    let before = digest();
    commit_text(
        &repo,
        "Cargo.toml",
        "[workspace.package]\nversion = \"1.1.0\"\n",
    );
    commit_text(
        &repo,
        "Cargo.lock",
        "name = \"pefleet\"\nversion = \"1.1.0\"\n",
    );
    assert_eq!(before, digest());
    for file in [
        ".github/workflows/ci.yml",
        ".github/workflows/release.yml",
        "packaging/mac-tests.sh",
        "packaging/mac-proof.sh",
        "packaging/github.sh",
        "packaging/expected-tree.sh",
        ".github/workflows/daily.yml",
        "crates/pefleet-extensions/src/main.rs",
        "tests/fake-gh",
        "Cargo.lock",
    ] {
        let old = digest();
        commit_text(&repo, file, "changed");
        assert_ne!(old, digest(), "{file}");
    }
}

#[test]
fn the_mac_partitions_the_actual_outside_inventory_exactly_once() {
    use crate::common::{read, script};
    let dir = Temp::new();
    script(
        &dir.join("cargo"),
        r#"#!/bin/bash
echo "$*" >> calls
case "$*" in
  *--ignored*) echo 'new::later: test' ;;
  *--list*)
    echo 'wait::now: test'
    echo 'other::wait::now: test'
    echo 'new::later: test'
    case "$FAULT" in
      duplicate) echo 'wait::now: test' ;;
      malformed) echo 'oops' ;;
      list) exit 1 ;;
    esac ;;
  *--exact*)
    case "$FAULT" in
      lost) exit 0 ;;
      cancel) exit 130 ;;
      fail) exit 1 ;;
    esac
    while [ "$1" != --exact ]; do shift; done
    shift
    for name; do
      echo "$name" >> selected
      if [ "$name" = new::later ]; then echo "test $name ... ignored"
      else echo "test $name ... ok"; fi
    done ;;
esac
"#,
    );
    let run = |role: &str, fault: &str| {
        let output = Command::new("bash")
            .arg(root().join("packaging/mac-tests.sh"))
            .arg(role)
            .env_clear()
            .env("FAULT", fault)
            .env("GITHUB_OUTPUT", dir.join(role))
            .env(
                "PATH",
                format!("{}:{}", dir.display(), path().to_str().unwrap()),
            )
            .current_dir(&*dir)
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            fault.is_empty(),
            "{role} {fault}: {output:?}"
        );
    };
    run("ci-wait", "");
    assert_eq!(read(&dir.join("selected")), "wait::now\n");
    run("ci-outside", "");
    let names = read(&dir.join("selected"));
    let mut names: Vec<_> = names.lines().collect();
    names.sort();
    assert_eq!(names, ["new::later", "other::wait::now", "wait::now"]);
    assert_eq!(read(&dir.join("ci-wait")), read(&dir.join("ci-outside")));
    assert!(!read(&dir.join("calls")).contains("--target"));
    for fault in ["lost", "cancel", "fail", "duplicate", "malformed", "list"] {
        run("ci-outside", fault);
    }
}

#[test]
fn mac_core_covers_the_other_targets_and_stops_on_unknown_targets_or_interrupts() {
    use crate::common::{read, script};
    let dir = Temp::new();
    script(
        &dir.join("cargo"),
        r#"#!/bin/bash
if [ "$1" = metadata ]; then
  jq -n --arg extra "$FAULT" '
    def package($name; $tests): {name:$name,targets:[$tests[]|{kind:["test"],test:true,name:.}]};
    {packages:[package("pefleet";["fork","outside","panics","parts"] + (if $extra=="new" then ["new"] else [] end)),
      package("pefleet-kernel";["invariants","spec"]),package("pefleet-extensions";["outside"])]}'
  exit
fi
echo "$*" >> calls
case "$*:$FAULT" in
  *--lib*:interrupt) exit 130 ;;
  *--lib*:failed) exit 101 ;;
esac
"#,
    );
    let run = |role: &str, fault: &str| {
        write(&dir.join("calls"), "");
        let output = Command::new("bash")
            .arg(root().join("packaging/mac-tests.sh"))
            .arg(role)
            .env_clear()
            .env("FAULT", fault)
            .env(
                "PATH",
                format!("{}:{}", dir.display(), path().to_str().unwrap()),
            )
            .current_dir(&*dir)
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            fault.is_empty(),
            "{role} {fault}: {output:?}"
        );
        read(&dir.join("calls"))
    };
    for role in ["ci-core", "candidate-core"] {
        let calls = run(role, "");
        for flag in [
            "--lib",
            "--bins",
            "--test fork",
            "--test panics",
            "--test parts",
            "--test invariants",
            "--test spec",
            "--doc",
            "--examples",
        ] {
            assert_eq!(calls.matches(flag).count(), 1, "{flag}: {calls}");
        }
        assert_eq!(
            calls.matches("--test outside").count(),
            usize::from(role == "ci-core")
        );
        assert!(calls.lines().all(|line| line.contains("--locked")
            && line.contains("--target aarch64-apple-darwin") == (role == "candidate-core")));
        assert!(run(role, "new").is_empty());
        assert!(run(role, "failed").contains("--doc"));
        assert!(!run(role, "interrupt").contains("--doc"));
    }
}
