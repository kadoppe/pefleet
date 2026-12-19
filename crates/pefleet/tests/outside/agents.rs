//! Goals with another agent than that of the settings: Codex CLI, on the terminals that can run it

use crate::common::Stage;
use crate::scene::{play_on_one_terminal, play_only_on};

/// tmux and Orca learn what an agent does from the hooks and the sessions of Claude Code.
#[test]
fn tmux_and_orca_refuse_codex_when_it_is_added() {
    for terminal in ["tmux", "orca"] {
        play_only_on(terminal, |s| {
            let said = s.refused("add a A --agent-kind codex");
            assert!(said.starts_with("a: workers in "), "{said}");
            assert!(said.contains("need Claude Code, which tells pefleet what it does, and not codex. Use Herdr or Rex for other agents"), "{said}");
            s.run("add b B");
        });
    }
}

#[test]
fn an_agent_kind_needs_a_name() {
    play_on_one_terminal(|s| {
        let said = s.refused("add a A --agent-kind ''");
        assert!(
            said.contains("--agent-kind needs the name of an agent"),
            "{said}"
        );
    });
}

/// Codex gets neither the arguments of the settings, which are for Claude Code, nor the permissions of Claude Code. The
/// kind is written down at the launch, also for a goal that had none of its own.
#[test]
fn herdr_starts_codex_with_its_own_arguments_only() {
    play_only_on("herdr", |s| {
        s.set("PEFLEET_AGENT_ARGS", "--model opus");
        s.run("add a A --agent-kind codex --agent-args '--approve-for-me'");
        s.run("add b B");
        s.run("tick");
        let calls = s.terminal_calls();
        let start = |id: &str| {
            let call = calls
                .iter()
                .find(|call| call.starts_with(&format!("agent start pf-{id} ")));
            call.unwrap_or_else(|| panic!("{calls:?}")).clone()
        };
        let codex = start("a");
        assert!(codex.contains(" --kind codex "), "{codex}");
        assert!(codex.ends_with(" -- --approve-for-me"), "{codex}");
        assert!(start("b").contains(" --kind claude "));
        assert!(start("b").contains(" --allowedTools="));
        // The arguments of the setting are for Claude Code.
        assert!(start("b").contains("--model opus"), "{}", start("b"));
        assert!(!codex.contains("opus"), "{codex}");
        assert_eq!(s.goal("a")["agent_kind"], "codex");
        assert_eq!(s.goal("b")["agent_kind"], "claude");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
    });
}

/// The limit of Codex says nothing about that of Claude Code.
#[test]
fn a_worker_of_codex_waits_for_its_limit_and_holds_up_only_codex() {
    play_only_on("herdr", |s| {
        s.set("PEFLEET_MAX_PARALLEL", "3");
        s.run("add a A --agent-kind codex");
        s.behave("a", "silent");
        s.run("tick");
        s.codex_meets_limit("a", 36000);
        s.run("tick");
        let limit = &s.goal("a")["usage_limit"];
        assert!(limit["until"].is_i64(), "{}\n{}", s.goal("a"), s.log());
        s.run("add b B --agent-kind codex");
        s.run("add c C");
        s.behave("c", "working");
        s.run("tick");
        assert_eq!(
            ["a", "b", "c"].map(|id| s.status(id)),
            ["running", "pending", "running"]
        );
    });
}

/// Codex reads its terminal before it takes messages, and its start changes its state in Herdr. What is typed then is lost,
/// as the request of a worker once was. Only its record tells that a request has arrived, so the request is typed again,
/// and it is the first message of the session after the text of AGENTS.md.
#[test]
fn a_worker_of_codex_gets_its_request_after_its_start_has_lost_the_first() {
    play_only_on("herdr", |s| {
        s.run("add a A --agent-kind codex");
        s.comes_up_slowly("a", 1);
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        assert_eq!(s.goal("a")["prompt_sends"], 2, "{}", s.log());
        let token = s.goal("a")["token"].as_str().unwrap().to_string();
        let messages = s.codex_messages("a");
        assert_eq!(messages.len(), 2, "{messages:?}");
        assert!(messages[0].starts_with("# AGENTS.md"), "{messages:?}");
        assert!(messages[1].contains(&format!("`{token}`")), "{messages:?}");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
    });
}

/// If the request is not in the record after the second attempt either, the goal does not wait for a stall to show it.
#[test]
fn a_worker_of_codex_whose_record_never_shows_its_request_is_parked_at_once() {
    play_only_on("herdr", |s| {
        s.run("add a A --agent-kind codex");
        s.comes_up_slowly("a", 2);
        s.run("tick");
        assert_eq!(s.status("a"), "park", "{}", s.log());
        let log = s.log();
        let why = "the agent has recorded no message with the request (typed twice)";
        assert!(log.contains(why), "{log}");
        let screen = "the screen of the worker ends with: › Ask Codex to do anything | › Ask Codex to do anything";
        assert!(log.contains(screen), "{log}");
        assert!(s.codex_messages("a").is_empty());
    });
}

/// The tests can run in a session of any agent. What they play must not pass for that session, or pefleet leaves out of
/// `wait` what the session has done itself.
#[test]
fn what_the_tests_play_knows_no_session_of_an_agent() {
    let stage = Stage::new();
    let command = stage.command("env", "herdr");
    let removed: Vec<_> = command
        .get_envs()
        .filter(|(_, value)| value.is_none())
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect();
    for name in ["CLAUDE_CODE_SESSION_ID", "CODEX_THREAD_ID"] {
        assert!(removed.iter().any(|it| it == name), "{name}: {removed:?}");
    }
}
