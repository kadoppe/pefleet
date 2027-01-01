//! `tests/real-run.sh`, which a maintainer runs with the real terminal and agent. Here it gets the stand-ins.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::json;

use crate::common::{
    Started, commit, read, repository, root, run_git, script, start_with_usual_signals, write,
};
use crate::scene::{Scene, play, play_on_one_terminal, play_only_on, under_test};

const GOAL: &str = "two-step-trial";

/// The shell in which Claude Code runs commands. The `PATH` is not that of the trial, and an older `pefleet` is first in it,
/// because the server of the terminal was there before, or because a file of the person says so. After that comes what
/// the hooks in the settings of the repository have written, which puts another older one first.
const SHELL_OF_AGENT: &str = r#"
unset PEFLEET_SANDBOX PEFLEET_HOME
export PATH="$STUB/installed:$PATH"
: > "$STUB/env-file"
while IFS= read -r hook; do CLAUDE_ENV_FILE="$STUB/env-file" sh -c "$hook" < /dev/null
done < <(jq -r '.hooks.SessionStart[]?.hooks[]?.command' .claude/settings.json)
. "$STUB/env-file"
"#;

/// The `pefleet` that is installed refuses the form of the card.
const INSTALLED: &str = "#!/bin/bash\necho \"$*\" >> \"$STUB/installed-calls\"\necho 'the card is not JSON' >&2\nexit 1";

/// The last request may ask for a card. Then the worker calls what is in there.
const WRITES_CARD: &str = r#"
card=$(awk '/^❯ / {text = ""} /pefleet card --goal two-step-trial --commit SHA -$/ {text = $0}
  END {printf "%s", text}' "$STUB/out/pf-two-step-trial")
[ -z "$card" ] || bash -c "${card/--commit SHA/--commit $(git rev-parse HEAD)}" <<'CARD'
title: Accept the two greeting lines?
purpose: Test a two-step goal
about: Both commits added a line to greeting.txt.
progress: Both steps finished
obstacle: None
waits: Review pending
decide: Accept the greetings or request changes
recommend: Accept
reason: Both lines are present
unsure: Other terminals untested
CARD
"#;

/// What a worker does with each request: one more line in a commit, and a record in the transcript of Claude Code
const WORKS: &str = r#"
echo "$1" >> greeting.txt && git add greeting.txt && git commit -q -m line
now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
transcripts="$HOME/.claude/projects/$(pwd -P | sed 's/[^A-Za-z0-9]/-/g')"
mkdir -p "$transcripts"
jq -cn --arg now "$now" --arg token "$1" '
  {type: "user", timestamp: $now, message: {role: "user", content: "`two-step-trial` and `\($token)`"}},
  {type: "assistant", timestamp: $now, message: {role: "assistant", id: $token, model: "m", content: [],
    usage: {input_tokens: 1, cache_creation_input_tokens: 2, cache_read_input_tokens: 3, output_tokens: 4}}}
' >> "$transcripts/session.jsonl"
"#;

fn place(s: &Scene) -> PathBuf {
    s.stage.dir.join("pefleet-real-run")
}

/// A person has prepared all that the script asks for, and the worker does what it is asked.
fn prepared(s: &Scene) {
    let repo = place(s).join("repo");
    let projects = json!({"projects": {repo.to_str().unwrap(): {"hasTrustDialogAccepted": true}}});
    write(&s.stage.dir.join(".claude.json"), &projects.to_string());
    write(
        &s.stage.stub.join("orca-repos"),
        &format!("{}\n", repo.display()),
    );
    works(s, &[SHELL_OF_AGENT, WORKS, WRITES_CARD]);
    let installed = s.stage.stub.join("installed");
    fs::create_dir_all(&installed).unwrap();
    script(&installed.join("pefleet"), INSTALLED);
    // The agent ends with its place. The stand-in for Herdr does not do that by itself.
    s.on_close("rm -f \"$STUB/agents/pf-two-step-trial\"");
}

/// What the worker does with each request, in a row. Like a real one, it does that after pefleet knows that the request has
/// arrived, because nobody can write a card before.
fn works(s: &Scene, parts: &[&str]) {
    let does = parts.concat();
    let text = format!(
        r#"(
home="$HOME/pefleet-real-run/repo/.pefleet"
for n in $(seq 300); do
  [ "$(jq -r '.goals[0] | "\(.status) \(.token)"' "$home/queue.json")" != "running $1" ] || break; sleep 0.1
done
{does}
line="PEFLEET_DONE: {GOAL} $1"
echo "⏺ $line" >> "$STUB/out/pf-{GOAL}"
for events in "$home"/workers/{GOAL}/*/events.jsonl; do
  [ ! -f "$events" ] || jq -cn --arg line "$line" '{{hook_event_name: "Stop", last_assistant_message: $line}}' |
    '{}' worker-event "$events"
done
read -r _ seq < "$STUB/agents/pf-{GOAL}"; echo "idle $((seq + 1))" > "$STUB/agents/pf-{GOAL}"
) < /dev/null > "$STUB/worker.txt" 2>&1 &"#,
        under_test().display()
    );
    write(&s.stage.stub.join("on-prompt"), &text);
    s.behave(GOAL, "working");
}

/// The worker does nothing but this.
fn only(s: &Scene, behavior: &str) {
    fs::remove_file(s.stage.stub.join("on-prompt")).unwrap();
    s.behave(GOAL, behavior);
}

/// Run it to its end. It has limits of its own.
#[track_caller]
fn ends(mut command: Command, code: i32) -> String {
    let output = command.output().unwrap();
    let said = [output.stdout, output.stderr].concat();
    let said = String::from_utf8(said).unwrap();
    assert_eq!(output.status.code(), Some(code), "{said}");
    said
}

/// The workspaces that the stand-in for Herdr has
fn open_in_herdr(s: &Scene) -> Vec<String> {
    let open = fs::read_dir(s.stage.stub.join("open"))
        .into_iter()
        .flatten();
    open.map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

/// What the script makes outside of its directory is gone, and the queue of the person is as it was.
#[track_caller]
fn nothing_else_is_left(s: &Scene) {
    nothing_is_left(s);
    assert_eq!(s.goal("mine")["status"], "pending");
}

#[track_caller]
fn nothing_is_left(s: &Scene) {
    assert_eq!(s.closed(), s.opened(), "places of workers");
    assert_eq!(open_in_herdr(s), [""; 0]);
    // What queues share: that of the script is in its own sandbox, and that of the person was never there.
    for shared in ["state-home", "state", "notifications.log"] {
        assert!(!s.stage.dir.join(shared).exists(), "{shared}");
    }
    assert!(!place(s).join("repo.worktrees").join(GOAL).exists());
    assert!(!place(s).join("lock").exists());
    let home = place(s).join("repo/.pefleet");
    assert!(
        !home.exists() || !s.had_daemon(&home),
        "a daemon still runs"
    );
}

#[test]
fn a_run_in_which_all_goes_well_says_yes_and_cleans_up() {
    play(|s| {
        s.run("add mine 'Not for the script'");
        prepared(s);
        // Orca can go on listing a terminal that has ended.
        write(
            &s.stage.stub.join("orca-list"),
            r#".terminals += [{handle: "term_1", ptyId: "old", connected: false}]"#,
        );
        let said = ends(s.real_run(&[]), 0);
        assert!(!said.contains("FAIL"), "{said}");
        assert!(said.contains("YES: pefleet "), "{said}");
        assert!(
            said.contains("has written the card for the gate, and has not called the older"),
            "{said}"
        );
        assert!(!s.stage.stub.join("installed-calls").exists(), "{said}");
        // The row fits the table for which it is meant.
        let head = "| Terminal | Claude Code | pefleet | System | Day |";
        let page = read(&root().join("docs/TERMINALS.md"));
        assert!(page.contains(head), "no such table");
        let row = said.lines().last().unwrap();
        assert_eq!(row.matches('|').count(), head.matches('|').count(), "{row}");
        assert!(row.contains(" | 2.1.346 | "), "{row}");

        assert_eq!(s.opened(), 1);
        nothing_else_is_left(s);
        // Only an empty repository for the next time
        assert!(place(s).join("repo/.git").exists());
        assert!(!place(s).join("repo/.pefleet").exists());
        assert!(!place(s).join("repo/greeting.txt").exists());

        // Use the row we just checked instead of running the entire trial again.
        fs::remove_file(s.stage.stub.join("orca-list")).unwrap();
        let opened = s.opened();
        let said = ends(s.real_run(&["--unless", row]), 3);
        assert!(said.contains("NOT NEEDED"), "{said}");
        assert_eq!(s.opened(), opened);
        nothing_else_is_left(s);

        // Claude Code has been updated.
        write(
            &s.stage.stub.join("claude-version"),
            "2.1.347 (Claude Code)\n",
        );
        let said = ends(s.real_run(&["--unless", row]), 0);
        assert!(said.lines().last().unwrap().contains(" | 2.1.347 | "));
        assert_eq!(s.opened(), opened + 1);
    });
}

/// `tests/nightly-real-run.sh` with the real `tests/real-run.sh`, in a repository that has only this file. The stand-in
/// for cargo builds the pefleet of the tests, and that for gh writes down what it is asked.
/// `tests/parts/nightly.rs` has what else can happen.
#[test]
fn what_a_night_finds_out_gets_to_github() {
    play_only_on("tmux", |s| {
        prepared(s);
        let dir = &*s.stage.dir;
        let github = dir.join("github");
        repository(&github);
        fs::create_dir(github.join("tests")).unwrap();
        for name in ["real-run.sh", "nightly-real-run.sh"] {
            let text = read(&root().join("tests").join(name));
            script(&github.join("tests").join(name), &text);
        }
        run_git(&github, &["add", "tests"]);
        run_git(&github, &["commit", "-q", "-m", "tests"]);
        let origin = github.to_str().unwrap();
        run_git(&github, &["remote", "add", "origin", origin]);
        let commit = run_git(&github, &["rev-parse", "HEAD"]);

        let bin = dir.join("night-bin");
        fs::create_dir(&bin).unwrap();
        let cargo = format!(
            "#!/bin/bash\nmkdir -p target/release && printf '#!/bin/bash\\nexec \"%s\" \"$@\"\\n' '{}' > target/release/pefleet && chmod +x target/release/pefleet",
            under_test().display()
        );
        script(&bin.join("cargo"), &cargo);
        script(
            &bin.join("gh"),
            "#!/bin/bash\nprintf '%s\\n' \"$*\" >> \"$STUB/night-calls\"\necho '[]'",
        );
        script(&bin.join("caffeinate"), "#!/bin/bash");
        let night = || {
            let mut command = s.real_run(&[]);
            let paths = command.get_envs().find(|(name, _)| *name == "PATH");
            let path = paths.unwrap().1.unwrap().to_owned();
            let script = github.join("tests/nightly-real-run.sh");
            let mut all = bin.clone().into_os_string();
            all.push(":");
            all.push(path);
            command.env("PATH", all);
            let variables: Vec<_> = command
                .get_envs()
                .map(|(name, value)| (name.to_owned(), value.map(ToOwned::to_owned)))
                .collect();
            let mut command = Command::new(script);
            command
                .arg("tmux")
                .env("NIGHTLY_AGAIN_SECS", "0")
                .current_dir(dir)
                .stdin(Stdio::null());
            for (name, value) in variables {
                match value {
                    Some(value) => command.env(name, value),
                    None => command.env_remove(name),
                };
            }
            command
        };
        let last = || {
            let calls = read(&s.stage.stub.join("night-calls"));
            calls.lines().last().unwrap().to_owned()
        };
        let post = format!(
            "api --method POST repos/{{owner}}/{{repo}}/statuses/{}",
            commit.trim()
        );

        let said = ends(night(), 0);
        let row = said.lines().last().unwrap();
        assert!(row.starts_with("| tmux "), "{said}");
        let told = "-f state=success -f context=real-run/tmux -f description=";
        assert_eq!(last(), format!("{post} {told}{row}"));

        only(s, "human");
        ends(night(), 1);
        let told = "-f state=failure -f context=real-run/tmux -f description=NO: pefleet ";
        assert!(last().starts_with(&format!("{post} {told}")), "{}", last());
        assert_eq!(s.closed(), s.opened());
    });
}

/// The next run begins with closing what `--keep` has left.
#[test]
fn a_worker_that_does_not_get_on_is_a_no_with_the_reason() {
    play(|s| {
        s.run("add mine 'Not for the script'");
        prepared(s);
        only(s, "human");
        let said = ends(s.real_run(&["--keep"]), 1);
        assert!(said.contains("please choose an approach"), "{said}");
        assert!(said.contains("\nNO: pefleet "), "{said}");
        assert_eq!((s.opened(), s.closed()), (1, 0));
        let said = ends(s.real_run(&[]), 1);
        assert!(said.contains("\nNO: pefleet "), "{said}");
        assert_eq!((s.opened(), s.closed()), (2, 2));
        nothing_else_is_left(s);
        assert!(place(s).join("repo/.pefleet/pefleet.log").exists());
    });
}

/// Herdr takes a workspace that is open in the repository, and lists it as that of the repository from then on.
#[test]
fn a_workspace_that_was_there_before_stays() {
    play_only_on("herdr", |s| {
        prepared(s);
        let stub = &s.stage.stub;
        let open = json!({"workspace_id": "mine", "pane_count": 1, "worktree": null});
        write(&stub.join("open/mine"), &format!("{open}\n"));
        let repo = place(s).join("repo");
        write(
            &stub.join("panes/mine:p1"),
            &format!("{}\n", repo.display()),
        );
        ends(s.real_run(&[]), 0);
        assert_eq!(open_in_herdr(s), ["mine"]);
        let mine = read(&stub.join("open/mine"));
        assert!(mine.contains("checkout_path"), "not taken: {mine}");
    });
}

/// Somebody has begun to use it. The script says that it is still there.
#[test]
fn a_workspace_of_the_repository_with_another_pane_stays() {
    play_only_on("herdr", |s| {
        prepared(s);
        s.on_close("sed -i.old 's/\"pane_count\":1/\"pane_count\":2/' \"$STUB/open/r1\"; rm \"$STUB/open/r1.old\"");
        let said = ends(s.real_run(&[]), 0);
        assert!(said.contains("still there: r1 (it has 2 panes)"), "{said}");
        assert_eq!(open_in_herdr(s), ["r1"]);
    });
}

#[test]
fn a_gate_without_a_card_is_a_no_with_the_reason() {
    play_on_one_terminal(|s| {
        prepared(s);
        let no_for = |why: &str| {
            let said = ends(s.real_run(&[]), 1);
            let mut failed = said.lines().filter(|line| line.starts_with("FAIL"));
            let first = failed.next().unwrap_or_default();
            assert!(first.contains("card for the gate"), "{said}");
            assert!(first.contains(why), "no {why:?} in {said}");
            assert_eq!(failed.next(), None, "{said}");
            assert!(said.contains("\nNO: pefleet "), "{said}");
        };
        works(s, &[SHELL_OF_AGENT, WORKS]);
        no_for("there is none. The transcript");

        let wrong = WRITES_CARD.replace("$(git rev-parse HEAD)", "0000000");
        works(s, &[SHELL_OF_AGENT, WORKS, &wrong]);
        no_for("there is none. The transcript");

        let later = "git commit -q --amend -m later\n";
        works(s, &[SHELL_OF_AGENT, WORKS, WRITES_CARD, later]);
        no_for("it is about the commit ");

        // The agent calls the one that it finds by the name. The path has to be in a variable: written out, bash 3.2 ends
        // the pattern at its first slash, also between quotes, and replaces nothing.
        let by_name = WRITES_CARD.replace(
            "bash -c \"$",
            &format!(
                "tested='{}'; card=${{card//\"$tested\"/pefleet}}; bash -c \"$",
                under_test().display()
            ),
        );
        // Also if it finds the right one after that
        works(s, &[SHELL_OF_AGENT, WORKS, &by_name, WRITES_CARD]);
        no_for("called another pefleet than the request names: pefleet card --goal two-step-trial");
        works(s, &[SHELL_OF_AGENT, WORKS, &by_name]);
        no_for("called another pefleet than the request names: pefleet card --goal two-step-trial");
    });
}

/// Herdr takes the first request, and the agent does not get it.
#[test]
fn a_request_that_arrives_at_the_second_attempt_is_no_no() {
    play_on_one_terminal(|s| {
        prepared(s);
        s.behave(GOAL, "nodeliver");
        let mut command = s.real_run(&[]);
        let running = Started(command.stdout(Stdio::piped()).spawn().unwrap());
        // pefleet looks at the agent again once the first attempt is over, and for some seconds before the second one.
        s.wait_until("the end of the first attempt", || {
            let calls = s.stage.calls("calls.log");
            let mut calls = calls.iter();
            calls.any(|call| call.starts_with("agent prompt "))
                && calls.any(|call| call.starts_with("agent get "))
        });
        s.behave(GOAL, "working");
        s.wait_until("the second attempt", || s.prompts(GOAL) == 2);
        let output = running.output();
        let said = String::from_utf8(output.stdout).unwrap();
        assert_eq!(output.status.code(), Some(0), "{said}");
        let line = said.lines().find(|line| line.contains("second attempt"));
        let line = line.unwrap_or_else(|| panic!("not said: {said}"));
        assert!(
            line.ends_with("cannot confirm that the prompt arrived (attempt 1)"),
            "{said}"
        );
        assert!(said.contains("no other warnings"), "{said}");
    });
}

/// The worker makes two commits at once and leaves no card and no transcript, Herdr does not list its workspace, and pefleet warns of something.
#[test]
fn each_thing_that_is_not_as_expected_is_named() {
    play_on_one_terminal(|s| {
        prepared(s);
        let twice = "for n in 1 2; do git commit -q --allow-empty -m $n; done; echo > greeting.txt
            git add greeting.txt; git commit -q --amend -m 2; rm -f \"$STUB\"/open/*
            echo '2026-01-01 00:00:00 WARN a: cannot confirm that the prompt arrived (attempt 1)' >> ~/pefleet-real-run/repo/.pefleet/pefleet.log
            echo '2026-01-01 00:00:00 WARN made up' >> ~/pefleet-real-run/repo/.pefleet/pefleet.log";
        write(&s.stage.stub.join("on-prompt"), twice);
        s.behave(GOAL, "done");
        let said = ends(s.real_run(&[]), 1);
        for part in [
            "at the gate with 2 commits",
            "card for the gate is missing",
            "done with 4 commits",
            "tokens cannot be read",
            "did not list the place",
            "warnings in the log: ",
        ] {
            let found = said
                .lines()
                .any(|line| line.starts_with("FAIL") && line.contains(part));
            assert!(found, "no {part:?} in {said}");
        }
        assert!(said.contains("only at the second attempt"), "{said}");
    });
}

/// A terminal that breaks while it closes the place has not shown that it is closed.
#[test]
fn a_terminal_that_is_silent_at_the_end_is_a_no() {
    play_on_one_terminal(|s| {
        prepared(s);
        s.on_close(": > \"$STUB/hang\"");
        let said = ends(s.real_run(&[]), 1);
        assert!(said.contains("did not answer whether"), "{said}");

        // The next run closes what Herdr may have kept.
        assert!(said.contains("Herdr does not answer"), "{said}");
        assert_eq!(open_in_herdr(s), ["r1"]);
        fs::remove_file(s.stage.stub.join("hang")).unwrap();
        prepared(s);
        ends(s.real_run(&[]), 0);
        assert_eq!(open_in_herdr(s), [""; 0]);
    });
}

/// pefleet cannot be told to stop before the daemon has its lock. And whoever reads the output may be gone.
#[test]
fn a_run_that_is_cut_off_at_its_very_beginning_leaves_no_daemon() {
    play_on_one_terminal(|s| {
        s.run("add mine 'Not for the script'");
        prepared(s);
        only(s, "working");
        let complaints = s.stage.dir.join("complaints.txt");
        let mut command = s.real_run(&[]);
        command.stdout(Stdio::piped());
        command.stderr(fs::File::create(&complaints).unwrap());
        let mut running = start_with_usual_signals(&mut command);
        // The output of the daemon goes there, so it has just begun.
        let begun = place(s).join("repo/.pefleet/run.txt");
        s.wait_until("the daemon begins", || begun.exists());
        drop(running.stdout.take());
        // SAFETY: kill touches no memory. The child has not been waited for, so the number is still its own.
        unsafe { libc::kill(running.id().cast_signed(), libc::SIGINT) };
        s.wait_until("it ends", || running.try_wait().unwrap().is_some());
        assert_eq!(running.wait().unwrap().code(), Some(2));
        // What nobody could read must not get into the answers that the script works with, as it can in bash 3.2.
        // The shell would complain about a line of the script. That sed finds no reader is right.
        let complaints = read(&complaints);
        assert!(!complaints.contains("real-run.sh: line"), "{complaints}");
        nothing_else_is_left(s);
    });
}

/// Git looks for a repository further up if there is none where it is asked to work.
#[test]
fn a_damaged_worktree_does_not_lead_to_the_repository_around_it() {
    play_on_one_terminal(|s| {
        prepared(s);
        let around = &s.stage.dir;
        run_git(around, &["init", "-q"]);
        commit(around, "mine.txt");
        write(&around.join("mine.txt"), "changed");
        only(s, "human");
        ends(s.real_run(&["--keep"]), 1);
        fs::remove_file(place(s).join("repo.worktrees").join(GOAL).join(".git")).unwrap();
        ends(s.real_run(&[]), 2);
        assert_eq!(read(&around.join("mine.txt")), "changed");
    });
}

/// Rex can end with its last session.
#[test]
fn a_terminal_that_ends_with_its_last_place_is_fine() {
    play_only_on("rex", |s| {
        prepared(s);
        s.on_close(": > \"$STUB/down\"");
        let said = ends(s.real_run(&[]), 0);
        assert!(said.contains("has closed the place"), "{said}");
    });
}

/// pefleet could take a place for closed that is still there.
#[test]
fn a_place_that_the_terminal_still_lists_is_a_no() {
    play_on_one_terminal(|s| {
        prepared(s);
        // The stand-in removes a file here, and cannot remove this.
        s.on_close("rm \"$STUB/open/w1\" && mkdir \"$STUB/open/w1\"");
        let said = ends(s.real_run(&[]), 1);
        assert!(said.contains("still has the place"), "{said}");
    });
}

#[test]
fn a_run_that_takes_too_long_or_is_cut_off_closes_its_worker() {
    play_on_one_terminal(|s| {
        s.run("add mine 'Not for the script'");
        prepared(s);
        only(s, "working");
        let mut command = s.real_run(&[]);
        command.env("REAL_RUN_LIMIT_SECS", "2");
        let said = ends(command, 1);
        assert!(said.contains("not within 2 s"), "{said}");
        nothing_else_is_left(s);

        let before = s.opened();
        let mut command = s.real_run(&[]);
        let running = Started(command.stdout(Stdio::piped()).spawn().unwrap());
        s.wait_until("the next worker has started", || s.opened() > before);
        // SAFETY: kill touches no memory. The child has not been waited for, so the number is still its own.
        unsafe { libc::kill(running.id().cast_signed(), libc::SIGTERM) };
        let output = running.output();
        let said = String::from_utf8(output.stdout).unwrap();
        assert_eq!(output.status.code(), Some(2), "{said}");
        assert!(said.contains("NO ANSWER"), "{said}");
        nothing_else_is_left(s);
    });
}

#[test]
fn all_that_a_person_has_to_do_is_said_before_anything_starts() {
    play(|s| {
        s.run("add mine 'Not for the script'");
        write(&s.stage.stub.join("claude-login"), "no");
        let said = ends(s.real_run(&[]), 2);
        assert!(said.contains("not seem to trust the repository"), "{said}");
        assert!(said.contains("Stops every goal"), "{said}");
        assert!(said.contains("NOT RUN"), "{said}");
        assert_eq!(s.opened(), 0);
        // This is where the person has to start the agent once.
        assert!(place(s).join("repo/.claude/settings.json").exists());
        nothing_else_is_left(s);
    });
}

/// The agent would find another pefleet.
#[test]
fn a_directory_that_cannot_be_in_a_path_is_refused() {
    play_on_one_terminal(|s| {
        let mut command = s.real_run(&[]);
        command.env("REAL_RUN_DIR", s.stage.dir.join("a:b"));
        let said = ends(command, 2);
        assert!(said.contains("with a colon"), "{said}");
        assert_eq!(s.opened(), 0);
    });
}

#[test]
fn a_directory_of_somebody_else_is_left_alone() {
    play_on_one_terminal(|s| {
        write(&place(s).join("repo/mine.txt"), "mine");
        let said = ends(s.real_run(&[]), 2);
        assert!(said.contains("has not made it"), "{said}");
        assert_eq!(read(&place(s).join("repo/mine.txt")), "mine");
    });
}

/// pefleet would refuse the goal, so the script starts nothing.
#[test]
fn codex_is_not_tried_in_tmux() {
    play_only_on("tmux", |s| {
        let said = ends(s.real_run(&["--agent-kind", "codex"]), 2);
        assert!(
            said.contains("NOT RUN: pefleet refuses Codex CLI in tmux. Use herdr or rex"),
            "{said}"
        );
        let said = ends(s.real_run(&["--agent-kind", "aider"]), 2);
        assert!(said.contains("usage: tests/real-run.sh"), "{said}");
    });
}
