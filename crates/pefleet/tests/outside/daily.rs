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
    let first = run("first", "0");
    assert!(first.contains("build -p pefleet-extensions"));
    assert!(first.contains("--workspace --exclude pefleet-extensions"));
    assert!(first.contains("--bin pefleet-extensions"));
    assert!(!first.contains("--test outside"));
    assert!(run("matched", "0").contains("start::"));
    let missed = run("remaining", "0");
    assert!(missed.contains("--test outside") && !missed.contains("start::"));
    assert!(run("full", "0").contains("--workspace --locked"));
    run("first", "1");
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
        "crates/pefleet-extensions/src/main.rs",
        "tests/fake-gh",
        "Cargo.lock",
    ] {
        let old = digest();
        commit_text(&repo, file, "changed");
        assert_ne!(old, digest(), "{file}");
    }
}
