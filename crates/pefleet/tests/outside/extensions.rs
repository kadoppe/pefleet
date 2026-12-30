//! Extensions that cannot run, and those that come with pefleet, each run by hand

use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};

use serde_json::{Value, json};

use crate::common::{commit_text, run_git};
use crate::scene::{Scene, play_on_one_terminal};

#[test]
fn a_check_that_is_not_executable_is_refused_and_parks_a_goal_that_is_there() {
    play_on_one_terminal(|s| {
        s.repository();
        s.extension("mine", "exit 0");
        let file = s.home().join("extensions/mine");
        let mode = |mode| fs::set_permissions(&file, Permissions::from_mode(mode)).unwrap();
        s.steps(&json!([{"name": "one", "prompt": "x", "checks": ["mine"]}]));
        s.run("add a A --steps-file steps.json");
        mode(0o644);

        let repair = format!("Repair: chmod +x {}", file.display());
        let refusal = |id: &str| format!("{id}: not executable: mine. {repair}");
        for (line, id) in [
            ("add b B --steps-file steps.json", "b"),
            ("check", "a"),
            (
                "adopt c C --steps-file steps.json --branch other --at one",
                "c",
            ),
        ] {
            s.git("branch -f other");
            let said = s.refused(line);
            assert!(said.contains(&refusal(id)), "{line}: {said}");
        }

        // The rounds go on, and a person hears how to repair it.
        s.behave("a", "commit:one.txt");
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        s.run("tick");
        let reason = s.goal("a")["park_reason"].to_string();
        let start = "cannot use the check mine: it is broken (exit code 126) [extensions/mine]: ";
        assert!(reason.contains(start), "{reason}");
        assert!(reason.contains(&repair), "{reason}");
        mode(0o755);
        s.run("accept a");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn github_pr_wants_a_pull_request_with_the_latest_commits() {
    play_on_one_terminal(|s| {
        s.repository();
        s.run("add a A");
        s.behave("a", "commit:one.txt");
        s.run("tick");
        s.answers("github/pr", 10, "no pull request for the branch pefleet/a");
        s.pull("pefleet/a", 1, "CLOSED");
        s.answers("github/pr", 10, "no pull request");
        s.pull("pefleet/a", 2, "OPEN");
        s.answers("github/pr", 0, "");
        let prs = fs::read_to_string(s.goal_dir("a").join("prs.json")).unwrap();
        let prs: Vec<Value> = serde_json::from_str(&prs).unwrap();
        let urls: Vec<_> = prs.iter().map(|pr| &pr["url"]).collect();
        assert_eq!(urls, ["https://github.invalid/pull/2"]);

        s.git("-C ../repo.worktrees/a commit -q --allow-empty -m more");
        s.answers("github/pr", 10, "different commits");
        s.github_is_down();
        s.answers("github/pr", 30, "error connecting");
    });
}

/// The goal `a` with a worktree, whose worker is still at it
fn at_work(s: &mut Scene) {
    s.repository();
    commit_text(&s.dir(), "src/old.rs", "one\ntwo\n");
    commit_text(&s.dir(), "docs/old.md", "one\ntwo\n");
    s.run("add a A");
    s.behave("a", "working");
    s.run("tick");
    s.set("PEFLEET_GATE_PROTECTED", "^prompts/|^src/login");
}

/// Commit a file as the worker of `a`.
#[track_caller]
fn work(s: &Scene, file: &str, text: &str) {
    commit_text(&s.worktree("a"), file, text);
}

/// git in the worktree of `a`
#[track_caller]
fn git(s: &Scene, words: &[&str]) {
    run_git(&s.worktree("a"), words);
}

#[test]
fn size_keeps_the_takeover_limit_after_merging_the_target() {
    play_on_one_terminal(|s| {
        s.repository();
        run_git(&s.dir(), &["checkout", "-b", "existing"]);
        commit_text(&s.dir(), "old", &"old\n".repeat(600));
        let start = s.tip("existing");
        run_git(&s.dir(), &["checkout", "main"]);
        s.git("remote add origin .");
        s.git("update-ref refs/remotes/origin/existing existing");
        s.git("branch -u origin/existing existing");
        s.run("add a A --branch existing --base main --pr https://github.invalid/pull/12");
        s.behave("a", "working");
        s.run("tick");
        assert_eq!(s.goal("a")["base_commit"], start.trim());
        assert_eq!(s.goal("a")["target"], "main");
        s.set("PEFLEET_PR_LINES", "1");
        work(s, "new", "one\n");
        s.answers("split/size", 0, "");
        commit_text(&s.dir(), "incoming", &"incoming\n".repeat(600));
        git(s, &["merge", "--no-edit", "main"]);
        s.answers("split/size", 0, "");
        work(s, "more", "two\n");
        s.answers("split/size", 10, "existing: 2 added, 0 deleted");
    });
}

/// Undo all that the worker has committed.
#[track_caller]
fn anew(s: &Scene) {
    git(s, &["reset", "-q", "--hard", "main"]);
}

#[test]
fn gate_docs_agrees_only_if_nothing_but_documents_has_changed() {
    play_on_one_terminal(|s| {
        at_work(s);
        s.answers("gate/docs", 20, "there is no change");
        work(s, "docs/new.md", "one\n");
        s.answers("gate/docs", 0, "1 line in 1 document\n");
        work(s, "docs/old.md", "one\n");
        work(s, "größe/a b.rst", "one\n");
        s.answers("gate/docs", 0, "3 lines in 3 documents\n");
        // What is not committed is for pefleet to notice. It does not count here.
        fs::write(s.worktree("a").join("src/old.rs"), "x").unwrap();
        s.answers("gate/docs", 0, "3 documents");

        work(s, "src/old.rs", "one\n");
        s.answers("gate/docs", 20, "src/old.rs is no document");
        for other in ["notes.md/run.sh", "requirements.txt", "page.mdx", "xmd"] {
            anew(s);
            work(s, other, "one\n");
            s.answers("gate/docs", 20, &format!("{other} is no document"));
        }
        // Code that becomes a document is gone as code.
        anew(s);
        git(s, &["mv", "src/old.rs", "docs/code.md"]);
        git(s, &["commit", "-q", "-m", "move"]);
        s.answers("gate/docs", 20, "src/old.rs is no document");
        anew(s);
        work(s, "docs/old.md", "one\n");
        s.set("PEFLEET_GATE_DOCS", "^notes/");
        s.answers("gate/docs", 20, "docs/old.md is no document");
        s.set("PEFLEET_GATE_DOCS", "^notes/\n");
        s.answers("gate/docs", 1, "more than one line");
        s.set("PEFLEET_GATE_DOCS", "(");
        s.answers("gate/docs", 1, "");
        // An empty expression would match everything.
        s.set("PEFLEET_GATE_DOCS", "");
        s.answers("gate/docs", 0, "1 line in 1 document");
        work(s, "src/old.rs", "one\n");
        s.answers("gate/docs", 20, "src/old.rs is no document");
    });
}

#[test]
fn both_conditions_leave_protected_files_to_a_person() {
    play_on_one_terminal(|s| {
        at_work(s);
        for file in [
            "prompts/impl.md",
            "Prompts/impl.md",
            "CLAUDE.md",
            "docs/Agents.md",
            "x/CLAUDE.local.md",
            "skills/x/SKILL.md",
            "GEMINI.md",
            ".claude/commands/x.md",
            "docs/.hidden.md",
        ] {
            work(s, file, "one\n");
            s.answers("gate/small", 20, &format!("{file} is protected"));
            s.answers("gate/docs", 20, &format!("{file} is protected"));
            anew(s);
        }
        // To remove one is a change too.
        commit_text(&s.dir(), "AGENTS.md", "one\n");
        anew(s);
        git(s, &["rm", "-q", "AGENTS.md"]);
        git(s, &["commit", "-q", "-m", "gone"]);
        s.answers("gate/docs", 20, "AGENTS.md is protected");

        anew(s);
        work(s, "docs/claude-and-agents.md", "one\n");
        s.answers("gate/docs", 0, "1 line");
        s.set("PEFLEET_GATE_PROTECTED", "(");
        s.answers("gate/docs", 1, "");
        s.answers("gate/small", 1, "");
        s.set("PEFLEET_GATE_PROTECTED", "");
        s.answers("gate/docs", 0, "1 line");
        s.answers("gate/small", 1, "PEFLEET_GATE_PROTECTED has to name");
    });
}

#[test]
fn gate_small_counts_lines_and_looks_at_long_ones() {
    play_on_one_terminal(|s| {
        at_work(s);
        s.answers("gate/small", 20, "there is no change");
        work(s, "src/new.rs", &"x\n".repeat(48));
        work(s, "src/old.rs", "one\n2\n");
        s.answers("gate/small", 0, "50 lines in 2 files\n");
        work(s, "src/more.rs", "x\n");
        s.answers("gate/small", 20, "51 lines in 3 files, and 50 are allowed");
        s.set("PEFLEET_GATE_LINES", "51");
        s.answers("gate/small", 0, "51 lines in 3 files\n");
        s.set("PEFLEET_GATE_LINES", "many");
        s.answers("gate/small", 1, "PEFLEET_GATE_LINES is not a number: many");
        s.set("PEFLEET_GATE_LINES", "");

        // Characters, and not bytes
        for (long, code) in [("é".repeat(500), 0), ("é".repeat(501), 20)] {
            anew(s);
            work(s, "src/a.rs", "++ short\n");
            work(s, "src/b.rs", &format!("{long}\n"));
            work(s, "src/c.rs", "short\n");
            let says = [
                "3 lines in 3 files",
                "src/b.rs has a new line of more than 500",
            ];
            s.answers("gate/small", code, says[usize::from(code != 0)]);
        }
        // To remove such a line is small.
        commit_text(&s.dir(), "src/long.rs", &"x".repeat(900));
        anew(s);
        work(s, "src/long.rs", "x\n");
        s.answers("gate/small", 0, "2 lines in 1 file");
    });
}

#[test]
fn a_change_that_lines_do_not_show_is_for_a_person() {
    play_on_one_terminal(|s| {
        at_work(s);
        let both = |code, text: &str| {
            s.answers("gate/docs", code, text);
            s.answers("gate/small", code, text);
        };
        let commit = |message| git(s, &["commit", "-q", "-a", "-m", message]);
        let a = s.worktree("a");

        work(s, "docs/b.md", "a\0b\n");
        both(20, "git does not show the lines of docs/b.md");
        anew(s);
        let pointer = |id: &str| {
            format!(
                "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 9\n",
                id.repeat(64)
            )
        };
        commit_text(&s.dir(), "docs/lfs.md", &pointer("a"));
        anew(s);
        work(s, "docs/lfs.md", &pointer("b"));
        both(20, "docs/lfs.md is in Git LFS");
        anew(s);
        symlink("../src/old.rs", a.join("docs/link.md")).unwrap();
        git(s, &["add", "docs/link.md"]);
        commit("link");
        both(20, "docs/link.md is a link or a submodule");
        anew(s);
        fs::set_permissions(a.join("docs/old.md"), Permissions::from_mode(0o755)).unwrap();
        commit("mode");
        both(20, "the mode of docs/old.md has changed");
        anew(s);
        fs::write(a.join("docs/run.md"), "#!/bin/sh\n").unwrap();
        fs::set_permissions(a.join("docs/run.md"), Permissions::from_mode(0o755)).unwrap();
        git(s, &["add", "docs/run.md"]);
        commit("program");
        s.answers("gate/docs", 20, "docs/run.md can be run as a program");
        s.answers("gate/small", 0, "1 line in 1 file");
        for name in ["docs/t\tb.md", "docs/n\nb.md", "docs/\"q.md"] {
            anew(s);
            work(s, name, "one\n");
            both(20, "has unusual characters");
        }
        // A submodule, which the repository can tell git to leave out
        anew(s);
        work(s, "docs/new.md", "one\n");
        let entry = format!("160000,{},docs/sub.md", s.tip("main").trim());
        git(s, &["update-index", "--add", "--cacheinfo", &entry]);
        git(s, &["commit", "-q", "-m", "submodule"]);
        let hidden = "[submodule \"sub\"]\n\tpath = docs/sub.md\n\tignore = all\n";
        fs::write(a.join(".gitmodules"), hidden).unwrap();
        both(20, "docs/sub.md is a link or a submodule");
    });
}

#[test]
fn the_repository_cannot_hide_a_change_from_the_conditions() {
    play_on_one_terminal(|s| {
        at_work(s);
        let a = s.worktree("a");
        work(s, "src/old.rs", "evil\n");
        // With this, git shows no lines of code, and this file is not committed.
        fs::write(a.join(".gitattributes"), "*.rs -diff\n").unwrap();
        s.answers(
            "gate/small",
            20,
            "git does not show the lines of src/old.rs",
        );
        fs::remove_file(a.join(".gitattributes")).unwrap();
        // Another commit in the place of the last one, and then another history
        let tip = s.tip("pefleet/a");
        let tree = run_git(&a, &["rev-parse", "main^{tree}"]);
        let fake = run_git(&a, &["commit-tree", "-p", "main", "-m", "x", tree.trim()]);
        git(s, &["replace", tip.trim(), fake.trim()]);
        s.answers("gate/docs", 20, "src/old.rs is no document");
        git(s, &["replace", "-d", tip.trim()]);
        let grafts = s.dir().join(".git/info/grafts");
        let before = run_git(&a, &["rev-parse", "HEAD~1"]);
        fs::write(&grafts, format!("{} {}", s.tip("main").trim(), before)).unwrap();
        s.answers("gate/docs", 20, "src/old.rs is no document");
    });
}

#[test]
fn the_conditions_compare_with_the_newest_target() {
    play_on_one_terminal(|s| {
        at_work(s);
        // The worker has merged what somebody else has brought to the remote. The local branch is old.
        commit_text(&s.dir(), "src/theirs.rs", "theirs\n");
        let newer = s.tip("main");
        s.git("reset -q --hard HEAD~1");
        work(s, "docs/new.md", "one\n");
        git(s, &["merge", "-q", "--no-edit", newer.trim()]);
        s.answers("gate/docs", 20, "src/theirs.rs is no document");
        s.git("remote add origin ../none");
        s.git(&format!("update-ref refs/remotes/origin/main {newer}"));
        s.answers("gate/docs", 0, "1 line in 1 document");
        // A fork can have anything under this name, unless the person has chosen it.
        s.git("update-ref -d refs/remotes/origin/main");
        s.git("remote add fork ../none");
        s.git(&format!("update-ref refs/remotes/fork/main {newer}"));
        s.answers("gate/docs", 20, "src/theirs.rs is no document");
        s.set("PEFLEET_BASE", "fork/main");
        s.answers("gate/docs", 0, "1 line in 1 document");
        s.set("PEFLEET_BASE", "HEAD");
        s.git("config branch.main.remote fork");
        s.git("config branch.main.merge refs/heads/main");
        s.git("config remote.fork.fetch +refs/heads/*:refs/remotes/fork/*");
        s.answers("gate/docs", 0, "1 line in 1 document");
        // Nor does it matter how far the target has moved since.
        s.git(&format!("reset -q --hard {newer}"));
        commit_text(&s.dir(), "src/later.rs", "later\n");
        s.answers("gate/docs", 0, "1 line in 1 document");
    });
}

#[test]
fn the_conditions_do_not_judge_what_they_cannot_compare() {
    play_on_one_terminal(|s| {
        s.repository();
        s.run("add first F");
        s.behave("first", "commit:docs/first.md");
        s.run("tick");
        s.run("tick");
        s.run("add a A --after first");
        s.behave("a", "working");
        s.run("tick");
        work(s, "docs/new.md", "one\n");
        s.answers(
            "gate/docs",
            20,
            "the goal started from work that is not on main",
        );
        s.git("merge -q pefleet/first");
        s.answers("gate/docs", 0, "1 line in 1 document");

        // git has lost a file, and the worktree still has it.
        let blob = run_git(&s.worktree("a"), &["rev-parse", "HEAD:docs/new.md"]);
        let (dir, file) = blob.trim().split_at(2);
        let lost = s.dir().join(".git/objects").join(dir).join(file);
        let kept = s.dir().join("kept");
        fs::rename(&lost, &kept).unwrap();
        s.answers("gate/docs", 1, "unable to read");
        fs::rename(&kept, &lost).unwrap();

        // Two places where the goal has left main
        commit_text(&s.dir(), "docs/main.md", "one\n");
        let (main, goal) = (s.tip("main"), s.tip("pefleet/a"));
        s.git(&format!("merge -q --no-edit {goal}"));
        git(s, &["merge", "-q", "--no-edit", main.trim()]);
        s.answers("gate/docs", 20, "does not show one place");
        s.git("branch -q -m main gone");
        s.answers("gate/docs", 20, "there is no branch main");
    });
}

#[test]
fn the_conditions_want_to_know_the_target() {
    play_on_one_terminal(|s| {
        s.repository();
        let start = s.tip("main");
        s.run(&format!("add a A --base {}", start.trim()));
        s.behave("a", "commit:docs/a.md");
        s.run("tick");
        s.answers(
            "gate/docs",
            20,
            "the goal has no branch that it is meant for",
        );
    });
}

#[test]
fn private_history_parks_before_the_next_check_and_redacts_both_logs() {
    play_on_one_terminal(|s| {
        s.repository();
        let file = s.home().join("policy");
        let write = |pattern: &str| {
            fs::write(&file, json!({"version":1,"patterns":[pattern]}).to_string()).unwrap();
            fs::set_permissions(&file, Permissions::from_mode(0o600)).unwrap();
        };
        write("ORBIT");
        s.set("PEFLEET_PRIVATE_HISTORY_FILE", file.to_str().unwrap());
        s.run("add b B");
        s.behave("b", "commit:ORBIT");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("b"), "done");
        s.extension("next", "echo reached");
        s.steps(&json!([{"name":"one","prompt":"x","checks":["changes/private-history","next"]}]));
        s.run("add a A --steps-file steps.json");
        s.behave("a", "commit:ORBIT");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        let reason = s.goal("a")["park_reason"].to_string();
        assert!(
            reason.contains("message") && !reason.contains("ORBIT"),
            "{reason}"
        );
        let logs = s.home().join("extension-logs");
        for suffix in ["out", "err"] {
            let log = logs.join(format!("a.changes.private-history.{suffix}"));
            assert!(!fs::read_to_string(log).unwrap().contains("ORBIT"));
        }
        assert!(!logs.join("a.next.out").exists());
        write("OTHER");
        s.run("accept a");
        assert_eq!(s.status("a"), "done");
        assert!(logs.join("a.next.out").exists());
    });
}
