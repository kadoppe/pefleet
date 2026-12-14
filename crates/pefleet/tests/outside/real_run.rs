//! `tests/real-run.sh`, which a maintainer runs with the real terminal and agent. Here it gets the stand-ins.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::json;

use crate::common::{read, root, write};
use crate::scene::{Scene, play, play_on_one_terminal};

const GOAL: &str = "two-step-trial";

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
    write(&s.stage.stub.join("on-prompt"), WORKS);
    // The agent ends with its place. The stand-in for Herdr does not do that by itself.
    s.on_close("rm -f \"$STUB/agents/pf-two-step-trial\"");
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

/// What the script makes outside of its directory is gone, and the queue of the person is as it was.
#[track_caller]
fn nothing_else_is_left(s: &Scene) {
    assert_eq!(s.closed(), s.opened(), "places of workers");
    let notes = s.stage.dir.join("state-home/pefleet/queues");
    assert_eq!(fs::read_dir(notes).map_or(0, Iterator::count), 0);
    assert!(!place(s).join("repo.worktrees").join(GOAL).exists());
    assert!(!place(s).join("lock").exists());
    assert_eq!(s.goal("mine")["status"], "pending");
}

#[test]
fn a_run_in_which_all_goes_well_says_yes_and_cleans_up() {
    play(|s| {
        s.run("add mine 'Not for the script'");
        prepared(s);
        let said = ends(s.real_run(&[]), 0);
        assert!(!said.contains("FAIL"), "{said}");
        assert!(said.contains("YES: pefleet "), "{said}");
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
    });
}

/// The next run begins with closing what `--keep` has left.
#[test]
fn a_worker_that_does_not_get_on_is_a_no_with_the_reason() {
    play(|s| {
        s.run("add mine 'Not for the script'");
        prepared(s);
        s.behave(GOAL, "human");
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
        s.behave(GOAL, "working");
        let mut command = s.real_run(&[]);
        command.env("REAL_RUN_LIMIT_SECS", "2");
        let said = ends(command, 1);
        assert!(said.contains("not within 2 s"), "{said}");
        nothing_else_is_left(s);

        let mut command = s.real_run(&[]);
        let running = command.stdout(Stdio::piped()).spawn().unwrap();
        s.wait_until("the second worker has started", || s.opened() == 2);
        // SAFETY: kill touches no memory. The child has not been waited for, so the number is still its own.
        unsafe { libc::kill(running.id().cast_signed(), libc::SIGTERM) };
        let output = running.wait_with_output().unwrap();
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

#[test]
fn a_directory_of_somebody_else_is_left_alone() {
    play_on_one_terminal(|s| {
        write(&place(s).join("repo/mine.txt"), "mine");
        let said = ends(s.real_run(&[]), 2);
        assert!(said.contains("has not made it"), "{said}");
        assert_eq!(read(&place(s).join("repo/mine.txt")), "mine");
    });
}
