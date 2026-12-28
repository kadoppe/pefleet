//! The last check of a local landing, run from the goal's worktree.
use super::scene::{Goal, Said, command};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

struct Land {
    g: Goal,
    check: Command,
    conflict_name: Option<&'static str>,
}
impl Land {
    fn new() -> Self {
        let g = Goal::new();
        for (file, text) in [
            (".gitignore", "*.ign\n"),
            ("both.txt", "1\n2\n3\n"),
            ("keep", "x"),
            ("README", "base\n"),
        ] {
            fs::write(g.repo().join(file), text).unwrap();
        }
        g.git(&["add", "."]);
        g.git(&["commit", "-qm", "files"]);
        g.git_in("a", &["rebase", "main"]);
        fs::write(g.worktree().join("README"), "base\ngoal\n").unwrap();
        g.git_in("a", &["commit", "-qam", "work"]);
        let mut check = g.command("extensions", "trunk/land");
        check
            .env("PEFLEET_GOAL_STATUS", "running")
            .env("PEFLEET_GOAL_BASE", g.tip("main"))
            .env("PEFLEET_STEP_APPROVED_BY", "person");
        let l = Self {
            g,
            check,
            conflict_name: None,
        };
        l.tested();
        l
    }
    fn git(&self, words: &str) -> String {
        self.g.git(&words.split_whitespace().collect::<Vec<_>>())
    }
    fn worker(&self, words: &str) -> String {
        self.g
            .git_in("a", &words.split_whitespace().collect::<Vec<_>>())
    }
    fn work(&self) -> String {
        self.g.tip("pefleet/a")
    }
    fn main(&self) -> String {
        self.g.tip("main")
    }
    fn tested(&self) {
        fs::write(self.g.state("tested"), format!("{}\n", self.work())).unwrap();
    }
    fn park(&mut self) {
        self.check.env("PEFLEET_GOAL_STATUS", "park");
    }
    fn approve(&mut self) {
        self.check.env("PEFLEET_STEP_COMMIT", self.work());
    }
    fn edit(&self, file: &str, text: impl AsRef<[u8]>) {
        fs::write(self.g.worktree().join(file), text).unwrap();
    }
    fn save(&self) {
        self.worker("add .");
        self.worker("commit -qm resolved");
        self.tested();
    }
    fn conflict(&mut self) {
        self.conflict_name = Some("both.txt");
        self.approve();
        let out = command("git")
            .current_dir(self.g.worktree())
            .args(["merge", "--no-edit", "main"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        self.check.env("PEFLEET_STEP_APPROVED_BY", "conditions");
    }
    fn resolve(goal: &str, trunk: &str, result: Option<&str>) -> Self {
        let mut l = Self::new();
        let both = |extra: &str| format!("1\n2\n3\n{extra}\n");
        l.edit("both.txt", both(goal));
        l.worker("commit -qam change");
        fs::write(l.g.repo().join("both.txt"), both(trunk)).unwrap();
        l.git("commit -qam trunk");
        l.conflict();
        if let Some(text) = result {
            l.edit("both.txt", both(text));
        }
        l.save();
        l
    }
    fn resolved(text: &str) -> Self {
        Self::resolve("goal", "trunk", Some(text))
    }
    fn snapshot(&self) -> (String, String, String, Vec<Option<Vec<u8>>>) {
        (
            self.main(),
            self.git("status --porcelain --ignored"),
            self.git("ls-files -s"),
            ["README", "one.txt", "both.txt", "f.ign"]
                .map(|name| fs::read(self.g.repo().join(name)).ok())
                .to_vec(),
        )
    }
    #[track_caller]
    fn stays(&mut self, code: i32, text: &str) -> Said {
        let before = self.snapshot();
        let said = Said::of(&mut self.check).answers(code, text);
        assert_eq!(before, self.snapshot());
        said
    }
    #[track_caller]
    fn lands(&mut self) {
        let expected = format!(
            "main moved from {} to {}",
            &self.main()[..12],
            &self.work()[..12]
        );
        let said = Said::of(&mut self.check).answers(0, &expected);
        let suffix = self
            .conflict_name
            .map(|file| format!(". Conflicts were resolved in {file}"))
            .unwrap_or_default();
        assert_eq!(said.out, format!("{expected}{suffix}\n"));
        assert_eq!(self.main(), self.work());
        assert!(self.git("reflog main").contains("pefleet: land a"));
    }
    fn diff(&self, from: &str) {
        let out = command("git")
            .current_dir(self.g.repo())
            .args([
                "diff",
                "--no-ext-diff",
                "--ignore-submodules=none",
                from,
                "pefleet/a",
                "--",
            ])
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(fs::read(self.g.state("landing.diff")).unwrap(), out.stdout);
    }
    fn meddle(&mut self, at: &str, action: &str) {
        self.intercept(
            at,
            &format!(r#"(cd "$REPO" && {action}) >/dev/null 2>&1 || exit 1"#),
        );
    }

    fn intercept(&mut self, at: &str, action: &str) {
        let git = self.g.path("bin/git");
        let script = format!(
            r#"#!/bin/bash
export PATH="$ORIGINAL"
case " $* " in
    *' {at} '*) {action} ;;
esac
exec git "$@"
"#
        );
        fs::write(&git, script).unwrap();
        fs::set_permissions(git, fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::var_os("PATH").unwrap();
        self.check
            .env("ORIGINAL", &path)
            .env("REPO", self.g.repo())
            .env(
                "PATH",
                std::env::join_paths(
                    std::iter::once(self.g.path("bin")).chain(std::env::split_paths(&path)),
                )
                .unwrap(),
            );
    }
}

#[test]
fn updates_checkout_and_keeps_unrelated_work() {
    let mut l = Land::new();
    for file in ["both.txt", "keep", "loose", "f.ign"] {
        fs::write(l.g.repo().join(file), "mine").unwrap();
    }
    l.git("add keep");
    l.lands();
    assert_eq!(
        l.git("status --porcelain"),
        " M both.txt\nM  keep\n?? loose"
    );
    for (file, text) in [
        ("README", "base\ngoal\n"),
        ("one.txt", "one.txt"),
        ("f.ign", "mine"),
    ] {
        assert_eq!(fs::read_to_string(l.g.repo().join(file)).unwrap(), text);
    }
    l.stays(0, "already contains");
    l.git("commit -qm later");
    l.stays(0, "already contains");
}
#[test]
fn files_in_the_way() {
    let mut l = Land::new();
    l.git("config merge.autoStash true");
    fs::write(l.g.repo().join("README"), "mine").unwrap();
    l.stays(20, "README");
    l.git("add README");
    l.stays(20, "README");
    l.git("restore -S -W README");
    fs::write(l.g.repo().join("one.txt"), "mine").unwrap();
    l.stays(20, "one.txt");
    fs::remove_file(l.g.repo().join("one.txt")).unwrap();
    l.edit("f.ign", "tracked");
    l.worker("add -f f.ign");
    l.save();
    l.approve();
    fs::write(l.g.repo().join("f.ign"), "mine").unwrap();
    l.stays(20, "f.ign");
    fs::remove_file(l.g.repo().join("f.ign")).unwrap();
    l.lands();
}
#[test]
fn operation_in_progress() {
    let mut l = Land::new();
    l.git("switch -qc other");
    l.g.commit("repo", "both.txt");
    l.git("switch -q main");
    let lock = l.g.repo().join(".git/index.lock");
    fs::write(&lock, "").unwrap();
    l.stays(30, "another git command");
    fs::remove_file(lock).unwrap();
    l.git("merge -q --no-ff --no-commit other");
    l.stays(20, "MERGE_HEAD");
    l.git("merge --abort");
    l.git("revert --no-commit HEAD");
    l.stays(20, "REVERT_HEAD");
    l.git("revert --abort");
    l.git("bisect start");
    l.stays(20, "rebase or bisect");
    l.git("checkout -q --detach");
    l.stays(20, "rebase or bisect");
    l.git("bisect reset");
    l.git("switch -q main");
    fs::write(l.g.repo().join("both.txt"), "main").unwrap();
    l.git("commit -qam main");
    l.worker("merge -q --no-edit main");
    l.tested();
    assert_eq!(
        command("git")
            .current_dir(l.g.repo())
            .args(["rebase", "other"])
            .output()
            .unwrap()
            .status
            .code(),
        Some(1)
    );
    l.stays(20, "rebase or bisect of main");
    l.git("rebase --abort");
    l.git("switch -q other");
    l.git("worktree add -q ../linked main");
    l.stays(20, l.g.path("linked").to_str().unwrap());
}
#[test]
fn unchecked_trunk() {
    let mut l = Land::new();
    l.git("switch -qc other");
    l.lands();
    assert_eq!(fs::read(l.g.repo().join("README")).unwrap(), b"base\n");
}
#[test]
fn needs_merged_and_tested_trunk() {
    let mut l = Land::new();
    for (target, why) in [
        ("", "no branch to land on"),
        ("none", "no local branch none"),
        ("pefleet/a", "nothing to land"),
    ] {
        l.check.env("PEFLEET_GOAL_TARGET", target);
        l.stays(20, why);
    }
    l.check
        .env("PEFLEET_GOAL_TARGET", "main")
        .env_remove("PEFLEET_GOAL_WORKTREE");
    l.stays(20, "Only a goal with a worktree");
    l.check.env("PEFLEET_GOAL_WORKTREE", l.g.worktree());
    l.g.commit("repo", "more");
    l.stays(10, "main has moved");
    l.worker("merge -q --no-edit main");
    l.stays(10, "no record");
    fs::write(l.g.state("tested"), "HEAD").unwrap();
    l.stays(10, "no record");
    fs::write(l.g.state("tested"), l.g.tip("pefleet/a^{tree}")).unwrap();
    l.stays(10, "write the captured ID alone");
    l.tested();
    l.lands();
}
#[test]
fn moving_trunk() {
    let mut l = Land::new();
    for (at, action) in [
        ("merge", "git commit --allow-empty -m mine"),
        (
            "update-ref",
            "git update-ref refs/heads/main $(git commit-tree -p main -m again main^{tree})",
        ),
    ] {
        let before = l.main();
        l.meddle(at, action);
        Said::of(&mut l.check).answers(10, "main has moved");
        assert_eq!(before, l.g.tip("main~1"));
        assert_eq!(
            l.git("log -1 --format=%s main"),
            if at == "merge" { "mine" } else { "again" }
        );
        if at == "merge" {
            l.worker("merge -q --no-edit main");
            l.git("switch -qc other");
        }
    }
}
#[test]
fn concurrent_checkout() {
    let mut l = Land::new();
    l.git("switch -qc other");
    l.meddle("update-ref", "git switch main");
    Said::of(&mut l.check).answers(
        20,
        &format!("somebody checked it out in {}", l.g.repo().display()),
    );
    assert_eq!(l.main(), l.work());
}
#[test]
fn aliases() {
    let mut l = Land::new();
    l.git("branch -m main master");
    l.git("symbolic-ref refs/heads/main refs/heads/master");
    l.stays(20, "main is only another name for master");
    l.git("symbolic-ref --delete refs/heads/main");
    l.check.env("PEFLEET_GOAL_TARGET", "master");
    l.git("config core.ignorecase true");
    l.git("symbolic-ref HEAD refs/heads/MASTER");
    Said::of(&mut l.check).answers(20, "has it checked out as MASTER");
}
#[test]
fn ignored_submodule() {
    let mut l = Land::new();
    l.git("config diff.ignoreSubmodules all");
    l.worker(&format!(
        "update-index --add --cacheinfo 160000,{},lib",
        l.work()
    ));
    l.worker("commit -qm bump");
    l.tested();
    l.stays(20, "more than the conflicts: lib.");
}
#[test]
fn human_resolution() {
    let mut l = Land::resolved("trunk\ngoal");
    l.check.env("PEFLEET_STEP_APPROVED_BY", "person");
    l.lands();
}
#[test]
fn keeps_both_sides() {
    Land::resolved("goal\ntrunk").lands();
}
#[test]
fn new_lines() {
    let mut l = Land::resolved("trunk and goal");
    l.stays(
        20,
        &format!(
            "what both sides did: both.txt. See {}",
            l.g.state("landing.diff").display()
        ),
    );
    l.diff("main");
    let before = l.main();
    for by in ["person", "verdict", ""] {
        l.check.env("PEFLEET_STEP_APPROVED_BY", by);
        l.lands();
        l.git(&format!("reset -q --hard {before}"));
    }
    l.check.env("PEFLEET_STEP_APPROVED_BY", "conditions");
    l.park();
    l.lands();
}
#[test]
fn follower() {
    let mut l = Land::resolved("trunk and goal");
    l.check.env("PEFLEET_STEP_APPROVED_BY", "follower");
    l.stays(20, "what both sides did: both.txt.");
}
#[test]
fn lost_trunk() {
    Land::resolved("goal").stays(20, "both sides did: both.txt.");
}
#[test]
fn repeated_line() {
    Land::resolved("goal\ntrunk\ngoal").stays(20, "both sides did: both.txt.");
}
#[test]
fn leftover_marks() {
    let mut l = Land::resolve("goal", "trunk", None);
    assert!(l.git("show pefleet/a:both.txt").contains("<<<<<<<"));
    l.stays(20, "both sides did: both.txt.");
}
#[test]
fn mode_and_link() {
    let mut l = Land::resolved("goal\ntrunk");
    let file = l.g.worktree().join("both.txt");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    l.save();
    l.stays(20, "both sides did: both.txt.");
    fs::remove_file(&file).unwrap();
    symlink("one.txt", file).unwrap();
    l.save();
    l.stays(20, "both sides did: both.txt.");
}
#[test]
fn binary_and_quoted() {
    let mut l = Land::new();
    for (file, base) in [("bin", "a\0b\n"), ("t\tb", "x\n")] {
        fs::write(l.g.repo().join(file), base).unwrap();
    }
    l.git("add .");
    l.git("commit -qm one");
    l.worker("merge -q --no-edit main");
    for (file, base) in [("bin", "a\0b\n"), ("t\tb", "x\n")] {
        l.edit(file, format!("{base}goal\n"));
        fs::write(l.g.repo().join(file), format!("{base}trunk\n")).unwrap();
    }
    l.save();
    l.git("commit -qam trunk");
    l.conflict();
    l.edit("bin", "a\0b\ngoal\ntrunk\n");
    l.edit("t\tb", "x\ngoal\ntrunk\n");
    l.save();
    l.stays(20, r#"both sides did: bin, "t\tb"."#);
}
#[test]
fn diff_like_lines() {
    let mut l = Land::resolve(
        "++ goal\n@@ goal\n-- goal",
        "++ trunk\nnext",
        Some("++ goal\n@@ goal\n-- goal\n++ trunk\nnext"),
    );
    l.lands();
    l.git("reset -q --hard pefleet/a^2");
    l.edit(
        "both.txt",
        "1\n2\n3\n++ goal\n@@ goal\n-- goal\n++ trunk\nnext\n++ new\n",
    );
    l.save();
    l.stays(20, "both sides did: both.txt.");
}
#[test]
fn lost_approved_edit() {
    let mut l = Land::new();
    let file = l.g.repo().join("c.txt");
    fs::write(&file, "x\n1\n2\n3\n4\n5\nlogin\n").unwrap();
    l.git("add .");
    l.git("commit -qm c");
    l.worker("merge -q --no-edit main");
    l.edit("c.txt", "x\ngoal\n1\n2\n3\n4\n5\nlogin 2\n");
    l.save();
    fs::write(file, "x\ntrunk\n1\n2\n3\n4\n5\nlogin\n").unwrap();
    l.git("commit -qam trunk");
    l.conflict();
    l.conflict_name = Some("c.txt");
    l.edit("c.txt", "x\ngoal\ntrunk\n1\n2\n3\n4\n5\n");
    l.save();
    l.stays(20, "both sides did: c.txt.");
    l.edit("c.txt", "x\ngoal\ntrunk\n1\n2\n3\n4\n5\nlogin 2\n");
    l.save();
    l.lands();
}
#[test]
fn renamed_conflicts() {
    let mut l = Land::new();
    fs::create_dir(l.g.repo().join("d")).unwrap();
    for name in ["a.txt", "d/one.txt", "d/two.txt", "gone.txt"] {
        fs::write(l.g.repo().join(name), "1\n2\n3\n4\n5\n6\n7\n8\n9\n").unwrap();
    }
    l.git("add .");
    l.git("commit -qm files");
    l.worker("merge -q --no-edit main");
    l.worker("mv a.txt b.txt");
    l.worker("mv d e");
    l.worker("mv gone.txt kept.txt");
    for name in ["b.txt", "kept.txt"] {
        l.edit(name, "1\n2\n3\n4\n5\n6\n7\n8\n9\ngoal\n");
    }
    l.save();
    fs::write(
        l.g.repo().join("a.txt"),
        "1\n2\n3\n4\n5\n6\n7\n8\n9\ntrunk\n",
    )
    .unwrap();
    fs::write(l.g.repo().join("d/new.txt"), "fresh").unwrap();
    l.git("rm -q gone.txt");
    l.git("add .");
    l.git("commit -qm trunk");
    l.conflict();
    l.worker("checkout -q HEAD -- b.txt kept.txt");
    l.worker("rm -qf --ignore-unmatch e/new.txt gone.txt a.txt");
    l.save();
    l.stays(20, "both sides did: ")
        .has("b.txt")
        .has("e/new.txt")
        .has("kept.txt");
}
#[test]
fn replaced_history() {
    let mut l = Land::resolved("evil\ntrunk");
    let fake = l.worker("commit-tree -p HEAD^1^ -m x HEAD^{tree}");
    l.worker(&format!("replace HEAD^1 {fake}"));
    l.stays(20, "both sides did: both.txt.");
}
#[test]
fn changed_after_approval() {
    let mut l = Land::resolved("trunk\ngoal");
    l.check.env("PEFLEET_STEP_APPROVED_BY", "person");
    l.park();
    l.edit("ä b.txt", "fix\n");
    l.save();
    let tree = command("git")
        .current_dir(l.g.repo())
        .args([
            "merge-tree",
            "--write-tree",
            &l.g.tip("pefleet/a^^"),
            &l.main(),
        ])
        .output()
        .unwrap();
    let tree = String::from_utf8(tree.stdout).unwrap();
    let expected = tree.lines().next().unwrap();
    let observations = l.g.state("observations");
    fs::create_dir(&observations).unwrap();
    l.check.env("PEFLEET_CHECK_OBSERVATION_DIR", &observations);
    let said = l.stays(20, "more than the conflicts: ä b.txt.");
    assert!(observations.join("changes_after_approval").is_dir());
    l.check
        .env("PEFLEET_CHECK_OBSERVATION_DIR", l.g.state("landing.diff"));
    assert_eq!(
        said.out,
        format!(
            "Look again, then accept (at a gate: approve) or reject. After the approval, the worker changed more than the conflicts: ä b.txt. See {}.\n",
            l.g.state("landing.diff").display()
        )
    );
    l.diff(expected);
    l.check.env("PEFLEET_GOAL_STATUS", "running");
    l.stays(20, "Look again");
    l.park();
    l.edit("ä b.txt", "fix\n2\n");
    l.save();
    l.stays(20, "Look again");
    l.diff(expected);
    // Even a different commit with the same tested tree needs its own receipt.
    l.worker("commit --allow-empty -qm same");
    l.stays(20, "Look again");
    assert_eq!(
        fs::read_to_string(l.g.state("shown")).unwrap(),
        format!("{} {}\n", l.work(), l.main())
    );
    l.lands();
}
#[test]
fn unknown_approval() {
    let mut l = Land::new();
    l.check.env_remove("PEFLEET_STEP_COMMIT");
    l.stays(20, "not known which commit");
    l.diff("main");
    l.park();
    l.lands();
}
fn stranger(l: &Land) {
    l.worker("switch -qc stranger main");
    l.edit("s.txt", "s");
    l.worker("add .");
    l.g.git_in("a", &["commit", "-qm", "the work of a stranger"]);
    l.worker("switch -q pefleet/a");
    l.worker("merge -q --no-edit stranger");
    l.tested();
}
#[test]
fn foreign_commits() {
    let mut l = Land::new();
    stranger(&l);
    l.stays(20, "not from this goal and not on main")
        .has("the work of a stranger");
    l.approve();
    l.stays(
        20,
        "Look again, then accept (at a gate: approve) or reject. It would also bring",
    );
    l.park();
    l.lands();
}
fn dependent() -> Land {
    let mut l = Land::new();
    l.git("branch first pefleet/a");
    l.check.env("PEFLEET_GOAL_BASE", l.work());
    l.g.commit("a", "own");
    l.approve();
    l.tested();
    l
}
#[test]
fn remote_trunk() {
    let mut l = dependent();
    l.stays(20, "not from this goal and not on main: ");
    l.git("remote add origin ../none");
    l.git("update-ref refs/remotes/origin/main first");
    l.git("switch -q --detach");
    l.lands();
}
fn reject(l: &mut Land) {
    l.check.env(
        "PEFLEET_GOAL_REJECTED_BASES",
        format!("first {}", l.g.tip("first")),
    );
}
#[test]
fn rejected_work() {
    let mut l = dependent();
    reject(&mut l);
    l.stays(20,r#"this goal started from first, which was rejected later. Use: pefleet reject a "Fit your work to the new first" --to impl."#).has(&format!("accept lands these commits: {}.",l.g.git(&["log","--format=%h %s","main..first"]).replace('\n',", "))).lacks("Look again").lacks("not from this goal");
    assert_eq!(
        fs::read_to_string(l.g.state("shown")).unwrap(),
        format!("{} {} with first\n", l.work(), l.main())
    );
    l.park();
    l.lands();
}
#[test]
fn later_rejection() {
    let mut l = dependent();
    l.stays(20, "Look again, then accept");
    l.park();
    reject(&mut l);
    l.stays(20, "started from first, which");
}
#[test]
fn separate_rejected_and_foreign() {
    let mut l = dependent();
    stranger(&l);
    l.check.env(
        "PEFLEET_GOAL_REJECTED_BASES",
        format!("first {}\nother {}", l.g.tip("first"), l.main()),
    );
    let said = l.stays(20, "started from first, which");
    let (first, rest) = said.out.split_once("It would also bring").unwrap();
    assert!(!first.contains("stranger"));
    assert!(rest.contains("the work of a stranger"));
    assert!(!rest.contains(&l.git("log -1 --format=%h first")));
}
#[test]
fn repaired_work() {
    let mut l = dependent();
    l.git("merge -q --ff-only first");
    l.g.commit("repo", "repaired");
    l.worker("merge -q --no-edit main");
    l.tested();
    reject(&mut l);
    l.lands();
}
#[test]
fn concurrent_attempts() {
    let mut l = Land::new();
    l.git("switch -qc other");
    l.git("worktree add -qb pefleet/b ../b main");
    l.g.commit("b", "second");
    let second = l.g.path("state-b");
    fs::create_dir(&second).unwrap();
    let b = l.g.tip("pefleet/b");
    fs::write(second.join("tested"), &b).unwrap();
    l.meddle("update-ref",r#"touch "$PEFLEET_GOAL_STATE/ready" && until test -f "$PEFLEET_GOAL_STATE/go"; do test "$SECONDS" -lt 15 || exit 1; sleep 0.02; done"#);
    let first = l
        .check
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let other = l
        .check
        .current_dir(l.g.path("b"))
        .env("PEFLEET_GOAL_ID", "b")
        .env("PEFLEET_GOAL_BRANCH", "pefleet/b")
        .env("PEFLEET_GOAL_WORKTREE", l.g.path("b"))
        .env("PEFLEET_GOAL_STATE", &second)
        .env("PEFLEET_STEP_COMMIT", b)
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !l.g.state("ready").exists() || !second.join("ready").exists() {
        assert!(start.elapsed() < Duration::from_secs(15));
        std::thread::sleep(Duration::from_millis(10));
    }
    fs::write(l.g.state("go"), "").unwrap();
    Said::of_child(first).answers(0, "main moved from");
    fs::write(second.join("go"), "").unwrap();
    Said::of_child(other).answers(10, "main has moved");
    assert_eq!(l.main(), l.work());
}
#[test]
fn checkout_races() {
    let mut l = Land::new();
    l.meddle("merge", "touch .git/index.lock");
    l.stays(30, "another git command");
    fs::remove_file(l.g.repo().join(".git/index.lock")).unwrap();
    let before = l.main();
    l.meddle("merge", "git switch -qc other");
    Said::of(&mut l.check).answers(20, "Somebody switched branches");
    assert_eq!(l.main(), before);
    assert_eq!(l.g.tip("other"), l.work());
}
#[test]
fn pinned_work() {
    let mut l = Land::new();
    let before = l.work();
    l.meddle("merge", "git -C ../a commit --allow-empty -qm later");
    Said::of(&mut l.check).answers(0, "main moved");
    assert_eq!(before, l.main());
    assert_ne!(l.work(), before);
}
#[test]
fn failed_merge_tree() {
    let mut l = Land::new();
    l.meddle("merge-tree", "exit 1");
    l.stays(1, "cannot merge the approved commit");
}
#[test]
fn unseen_conflict_overwrites_diff() {
    let mut l = Land::resolved("surprise");
    l.g.commit("a", "extra");
    l.tested();
    l.stays(20, "more than the conflicts: extra.")
        .has("what both sides did: both.txt");
    l.diff("main");
}
#[test]
fn changed_trunk_invalidates_receipt() {
    let mut l = Land::new();
    l.check.env_remove("PEFLEET_STEP_COMMIT");
    l.stays(20, "Look again");
    l.park();
    l.git("merge --ff-only pefleet/a^");
    l.stays(20, "Look again");
    l.lands();
}

#[test]
fn failed_remote_listing_leaves_foreign_work_for_review() {
    let mut l = dependent();
    l.intercept("remote", "exit 1");
    l.stays(20, "not from this goal and not on main");
}

#[test]
fn failed_checkout_probe_only_says_what_the_person_can_do() {
    let mut l = Land::new();
    l.intercept("--is-inside-work-tree", "echo missing >&2; exit 1");
    l.stays(20, "git does not say where its files are");
}

#[test]
fn failed_diff_does_not_leave_an_old_patch_or_issue_a_receipt() {
    let mut l = Land::new();
    l.g.commit("a", "extra");
    l.tested();
    let path = l.g.state("landing.diff");
    fs::write(&path, "old").unwrap();
    l.intercept("diff --no-ext-diff", "echo partial; exit 1");
    l.stays(1, "");
    assert_eq!(fs::read(path).unwrap(), b"partial\n");
    assert!(!l.g.state("shown").exists());
}
