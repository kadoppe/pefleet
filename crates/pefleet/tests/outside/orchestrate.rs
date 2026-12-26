//! The person's agent is chosen independently of the workers.
use crate::common::{read, write};
use crate::scene::play_on_one_terminal;

const KIND: &str = "PEFLEET_ORCHESTRATE_KIND";
const ID: &str = "019aca01-7498-78e4-abcd-123456789012";

#[test]
fn changing_workers_leaves_the_person_with_their_agent() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_AGENT_KIND", "codex");
        assert_eq!(s.try_run("orchestrate"), Some(7));
        assert!(s.stage.stub.join("claude-started").exists());

        s.set("PEFLEET_AGENT_KIND", "claude");
        s.set("PEFLEET_AGENT_ARGS", "worker-only");
        s.set(KIND, "claude");
        write(&s.home().join("pefleet.conf"), &format!("{KIND}=codex\n"));
        write(&s.stage.stub.join("interactive"), "");
        s.set("HERDR_TAB_ID", "w1:t2");
        s.set("PEFLEET_ORCHESTRATE_NAME", "my queue");
        assert_eq!(s.try_run("orchestrate"), Some(8));
        let started = read(&s.stage.stub.join("codex-started"));
        let fields: Vec<_> = started.split_terminator('\0').collect();
        assert_eq!(fields.len(), 4, "{fields:?}");
        assert_eq!(fields[1], s.dir().canonicalize().unwrap().to_str().unwrap());
        assert!(fields[3].contains(s.home().to_str().unwrap()));
        assert!(fields[3].contains("pefleet help"));
        assert!(fields[3].contains("pefleet insights --json"));
        assert_eq!(s.stage.count("calls.log", "tab rename w1:t2 my queue"), 1);
    });
}

#[test]
fn resume_the_chosen_thread_with_the_briefing_and_one_question() {
    play_on_one_terminal(|s| {
        s.set(KIND, "codex");
        write(&s.stage.stub.join("interactive"), "");
        let question = "how is it\ngoing? $(false)";
        let line = format!("orchestrate resume {ID} --model mine '{question}'");
        assert_eq!(s.try_run(&line), Some(8));
        let started = read(&s.stage.stub.join("codex-started"));
        let fields: Vec<_> = started.split_terminator('\0').skip(3).collect();
        assert_eq!(fields.len(), 5);
        assert_eq!(fields[..4], ["resume", ID, "--model", "mine"]);
        assert!(fields[4].contains("pefleet insights --json"));
        assert!(fields[4].ends_with(&format!("\n{question}")));
        assert!(!s.stage.stub.join("claude-calls.log").exists());
        assert_eq!(s.try_run("orchestrate -- --last"), Some(8));
        assert!(read(&s.stage.stub.join("codex-started")).ends_with("\n--last\0"));
    });
}

#[test]
fn a_bad_choice_never_starts_another_conversation() {
    play_on_one_terminal(|s| {
        s.set(KIND, "other");
        assert!(s.refused("orchestrate").contains(KIND));
        s.set(KIND, "codex");
        for args in [
            "resume",
            "resume --last",
            "--model mine resume",
            "resume wrong",
            "--model",
            "--unknown",
            "two words",
        ] {
            assert!(s.refused(&format!("orchestrate {args}")).contains("UUID"));
        }
        assert!(!s.stage.stub.join("codex-calls.log").exists());
        assert!(!s.stage.stub.join("claude-started").exists());
        let isolated = s.stage.stub.clone();
        s.set("PATH", isolated.to_str().unwrap());
        assert!(s.refused("orchestrate").contains("codex"));
    });
}

#[test]
fn queue_delegation_on_start_and_resume() {
    play_on_one_terminal(|s| {
        s.set(KIND, "codex");
        write(&s.stage.stub.join("interactive"), "");
        for args in [String::new(), format!(" resume {ID}")] {
            for question in [
                "Draft a release workflow patch and automatic approval condition in scratch and run tests while the issue awaits approval.",
                "Inspect the queue and prepare a card.",
                "",
            ] {
                let line = if question.is_empty() {
                    format!("orchestrate{args}")
                } else {
                    format!("orchestrate{args} '{question}'")
                };
                assert_eq!(s.try_run(&line), Some(8));
                let started = read(&s.stage.stub.join("codex-started"));
                let fields: Vec<_> = started.split_terminator('\0').skip(3).collect();
                let (turn, options) = fields.split_last().unwrap();
                if args.is_empty() {
                    assert!(options.is_empty());
                } else {
                    assert_eq!(options, ["resume", ID]);
                }
                let (briefing, request) = turn.split_once('\n').unwrap();
                let expected = include_str!("../texts/briefing.txt")
                    .trim_end()
                    .replace("DIR/repo/.pefleet", "DIR/home")
                    .replace(
                        "`PROGRAM ",
                        "`PEFLEET_SANDBOX=DIR PEFLEET_HOME=DIR/home PROGRAM ",
                    )
                    .replace("DIR", s.dir().to_str().unwrap())
                    .replace(
                        "PROGRAM",
                        &pefleet::drivers::program::quoted(&crate::scene::under_test()),
                    );
                assert_eq!(briefing, expected);
                let expected = if question.is_empty() {
                    "Wait for the person's instructions before taking any action."
                } else {
                    question
                };
                assert_eq!(request, expected);
            }
        }
    });
}

#[test]
fn the_queue_executable_survives_a_different_path() {
    play_on_one_terminal(|s| {
        let selected = s.dir().join("queue's program");
        std::os::unix::fs::symlink(crate::scene::under_test(), &selected).unwrap();
        s.call_by(&selected);
        crate::common::script(&s.stage.stub.join("pefleet"), "#!/bin/sh\nexit 44");
        let path = format!(
            "{}:{}",
            s.stage.stub.display(),
            s.stage.path().to_string_lossy()
        );
        s.set("PATH", &path);
        let expected = pefleet::drivers::program::quoted(&selected);
        assert_eq!(s.try_run("orchestrate"), Some(7));
        let started = read(&s.stage.stub.join("claude-started"));
        assert!(started.contains(&format!("{expected} help")), "{started}");
        assert!(
            s.run("monitor status")
                .contains(&format!("{expected} start"))
        );
    });
}
