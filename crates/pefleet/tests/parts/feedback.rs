//! The scripts of the skill `give-feedback`. Every session and queue here is made up. Each call says where the sessions
//! are, and has a home of its own, so that no test can reach those of a person.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{Temp, repository, root, run_git, write};
use serde_json::{Value, json};

const SINCE: &str = "2026-01-10 09:00";

/// A key that looks real, in two parts so that no scanner takes it for one
const KEY: [&str; 2] = ["AKIA", "ABCDEFGHIJKLMNOP"];

struct Desk {
    dir: Temp,
    repo: PathBuf,
}

impl Desk {
    fn new() -> Self {
        let dir = Temp::new();
        let repo = dir.join("rocket");
        repository(&repo);
        Desk { dir, repo }
    }

    /// A script, with its exit code, the standard output and the standard error
    fn run(
        &self,
        script: &str,
        args: &[&str],
        variables: &[(&str, &Path)],
    ) -> (i32, String, String) {
        let scripts = root().join("claude-plugin/skills/give-feedback/scripts");
        let mut command = Command::new(scripts.join(script));
        command.args(args).current_dir(&self.repo);
        for name in ["PEFLEET_TRANSCRIPT_ROOT", "CLAUDE_CONFIG_DIR"] {
            command.env_remove(name);
        }
        command.env("HOME", self.dir.join("home")).env("TZ", "UTC");
        command.env("PATH", common::path());
        command.envs(variables.iter().copied());
        let output = command.output().unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (
            output.status.code().unwrap(),
            text(output.stdout),
            text(output.stderr),
        )
    }

    fn projects(&self) -> PathBuf {
        self.dir.join("projects")
    }

    fn sessions(&self) -> (i32, String, String) {
        let projects = self.projects();
        let args = ["--since", SINCE, "--root", projects.to_str().unwrap()];
        self.run("sessions.sh", &args, &[])
    }

    /// The file of a session that was started in a directory
    fn session(&self, projects: &Path, started: &Path, id: &str, records: &[Value]) -> PathBuf {
        let name = started.to_str().unwrap();
        let name = name.replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let lines: Vec<_> = records.iter().map(|record| format!("{record}\n")).collect();
        let file = projects.join(name).join(format!("{id}.jsonl"));
        write(&file, &lines.concat());
        file
    }
}

fn at(time: &str) -> String {
    format!("2026-01-10T{time}:00.123Z")
}

fn said(time: &str, text: &str) -> Value {
    json!({"type": "user", "timestamp": at(time), "version": "2.1.346", "message": {"role": "user", "content": text}})
}

/// The same record with more keys, or others
fn with(mut record: Value, more: Value) -> Value {
    let more = more.as_object().unwrap().clone();
    record.as_object_mut().unwrap().extend(more);
    record
}

fn called(time: &str, id: &str, command: &str) -> Value {
    let call = json!({"type": "tool_use", "id": id, "name": "Bash", "input": {"command": command}});
    json!({"type": "assistant", "timestamp": at(time), "version": "2.1.346", "message": {"role": "assistant", "content": [call]}})
}

fn failed(time: &str, id: &str, answer: &str) -> Value {
    let result =
        json!({"type": "tool_result", "tool_use_id": id, "is_error": true, "content": answer});
    json!({"type": "user", "timestamp": at(time), "message": {"role": "user", "content": [result]}})
}

/// What a person has typed is there, however it got into the session, and nothing else
#[test]
fn it_prints_what_the_person_has_typed() {
    let desk = Desk::new();
    let (projects, repo) = (desk.projects(), &desk.repo);
    let other = desk.dir.join("spare");
    run_git(repo, &["worktree", "add", "-q", other.to_str().unwrap()]);
    let queued = |prompt: &str, mode: &str| {
        let attachment = json!({"type": "queued_command", "commandMode": mode, "prompt": prompt});
        json!({"type": "attachment", "timestamp": at("10:05"), "attachment": attachment})
    };
    let key = KEY.concat();
    let parts =
        json!({"message": {"content": [{"type": "text", "text": "in parts"}, {"type": "image"}]}});
    let first = desk.session(
        &projects,
        repo,
        "a",
        &[
            with(said("08:00", "before the period"), json!({})),
            said("10:00", "why is it\nparked again?"),
            with(said("10:01", "-"), parts),
            with(said("10:02", "from the system 1"), json!({"isMeta": true})),
            with(said("10:02", "from the system 2"), json!({"origin": {"kind": "task-notification"}})),
            with(said("10:02", "from the system 3"), json!({"isSidechain": true})),
            with(said("10:02", "from the system 4"), json!({"isCompactSummary": true})),
            said("10:02", "<local-command-stdout>from the system 5</local-command-stdout>"),
            said("10:03", &format!("the key is {key} <system-reminder>from the system 6</system-reminder>")),
            with(said("10:04", "with an origin"), json!({"origin": {"kind": "human"}})),
            queued("while it works", "prompt"),
            queued("from the system 7", "task-notification"),
            said("10:06", "<command-name>/pefleet:operate</command-name><command-args>take over</command-args>"),
            said("10:07", "<command-name>/clear</command-name><command-args></command-args>"),
            said("10:08", "[Request interrupted by user]"),
            said("10:09", "<bash-input>pefleet stop x</bash-input>"),
            said("10:09", "<bash-stdout></bash-stdout><bash-stderr>stop takes no goal</bash-stderr>"),
            called("10:10", "1", "cd x && pefleet add a --nope"),
            failed("10:10", "1", "unknown option: --nope"),
            called("10:11", "2", "ls /x/pefleet; git status"),
            failed("10:11", "2", "from the system 8"),
            said("10:12", "This is a request from pefleet. From the system 9, PEFLEET_DONE"),
        ],
    );
    // Claude Code may be writing the last line.
    write(&first, &(common::read(&first) + r#"{"type":"user","mess"#));
    desk.session(
        &projects,
        &other,
        "b",
        &[said("11:00", "in a worktree of mine")],
    );
    let request = said(
        "11:00",
        "This is a request from pefleet. End with `PEFLEET_DONE`",
    );
    let nudge = said("11:01", "from the system 10");
    desk.session(
        &projects,
        &other,
        "worker",
        &[request.clone(), nudge.clone()],
    );
    desk.session(&projects, repo, "without-worktree", &[request, nudge]);
    desk.session(
        &projects,
        &desk.dir.join("elsewhere"),
        "c",
        &[said("11:00", "from the system 11")],
    );

    let (code, out, err) = desk.sessions();
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    let lines: Vec<_> = out
        .lines()
        .filter(|line| line.starts_with("2026"))
        .collect();
    let expected = [
        "2026-01-10 10:00 said: why is it / parked again?",
        "2026-01-10 10:01 said: in parts",
        "2026-01-10 10:03 said: the key is [secret]",
        "2026-01-10 10:04 said: with an origin",
        "2026-01-10 10:05 said: while it works",
        "2026-01-10 10:06 said: /pefleet:operate take over",
        "2026-01-10 10:08 interrupted",
        "2026-01-10 10:09 ran by hand: pefleet stop x => stop takes no goal",
        "2026-01-10 10:10 failed: cd x && pefleet add a --nope => unknown option: --nope",
        "2026-01-10 11:00 said: in a worktree of mine",
    ];
    assert_eq!(lines, expected);
    assert!(out.starts_with(&format!("since {SINCE} until 2")), "{out}");
    let sum = "2 sessions, 2 of workers left out, 9 messages, 1 failed calls of pefleet, Claude Code 2.1.346\n";
    assert!(out.contains(sum), "{out}");
}

/// "I could not look" must never look like "nothing was said".
#[test]
fn it_says_so_if_the_format_has_changed() {
    let good = || {
        let mut records = vec![said("10:00", "hello")];
        records.extend((1..4).map(|n| called(&format!("10:0{n}"), "1", "ls")));
        records
    };
    type Change = fn(&mut Value);
    let changes: [(&str, Change); 6] = [
        ("a message of an unknown type", |record| {
            record["type"] = json!("turn")
        }),
        ("a message of an unknown type", |record| {
            record.as_object_mut().unwrap().remove("type");
        }),
        ("no time of a known form", |record| {
            record["timestamp"] = json!(1_768_039_200)
        }),
        ("a message of an unknown form", |record| {
            let content = record["message"]["content"].take();
            record["message"] = json!({"role": record["type"], "body": content});
        }),
        ("a message of an unknown form", |record| {
            let content = record["message"]["content"].take();
            record["message"]["content"] = json!({"text": content});
        }),
        ("no text of a person", |record| {
            if record["type"] == "user" {
                record["message"]["content"] = json!([{"type": "words", "words": "hello"}]);
            }
        }),
    ];
    for (why, change) in changes {
        let desk = Desk::new();
        let mut records = good();
        records.iter_mut().for_each(change);
        desk.session(&desk.projects(), &desk.repo, "new", &records);
        desk.session(&desk.projects(), &desk.repo, "old", &good());
        let (code, out, err) = desk.sessions();
        assert_eq!(code, 3, "{why}: {out}{err}");
        let expected =
            format!("cannot read 1 of 2 sessions ({why}), written by Claude Code 2.1.346");
        assert!(err.contains(&expected), "{err}");
        assert!(out.contains("10:00 said: hello"), "{out}");
    }
}

/// A session can go on with a newer version of Claude Code. What it has from before must not hide that.
#[test]
fn it_notices_a_format_that_changed_within_a_session() {
    let desk = Desk::new();
    let mut new = said("10:00", "in another form");
    new["message"]["content"] = json!({"text": "in another form"});
    let records = [said("08:00", "before the period"), new];
    desk.session(&desk.projects(), &desk.repo, "a", &records);
    let (code, _, err) = desk.sessions();
    assert_eq!(code, 3, "{err}");

    // A change before the period is of no interest.
    let records = [
        with(records[1].clone(), json!({"timestamp": at("08:00")})),
        said("10:00", "hello"),
    ];
    desk.session(&desk.projects(), &desk.repo, "a", &records);
    assert_eq!(desk.sessions().0, 0);
}

/// If Claude Code gets another word for a person, somebody has to notice that nothing is left.
#[test]
fn it_names_who_else_has_sent_messages() {
    let desk = Desk::new();
    let by = |kind: &str| {
        with(
            said("10:00", "not shown"),
            json!({"origin": {"kind": kind}}),
        )
    };
    let calls = (1..4).map(|n| called(&format!("10:0{n}"), "1", "ls"));
    let records: Vec<_> = [by("schedule"), by("schedule"), by("peer")]
        .into_iter()
        .chain(calls)
        .collect();
    desk.session(&desk.projects(), &desk.repo, "a", &records);
    let (code, out, err) = desk.sessions();
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(
        out.ends_with("no person has sent them: peer (1), schedule (2)\n"),
        "{out}"
    );
    assert!(!out.contains("not shown"), "{out}");
}

#[test]
fn only_failed_calls_of_pefleet_count() {
    let desk = Desk::new();
    let mut records = vec![said("10:00", "what does PEFLEET_DONE mean?")];
    for (n, command) in [
        "/usr/local/bin/pefleet add",
        "\"$HOME/bin/pefleet\" list",
        "cd x\nA=1 pefleet stop",
        "if true; then pefleet check; fi",
        "grep -rn pefleet src",
        "cat /x/pefleet README",
    ]
    .iter()
    .enumerate()
    {
        let (time, id) = (format!("10:1{n}"), n.to_string());
        records.extend([
            called(&time, &id, command),
            failed(&time, &id, &format!("answer {n}")),
        ]);
    }
    let refused = "The user doesn't want to proceed with this tool use.";
    records.extend([
        called("10:20", "r", "pefleet stop"),
        failed("10:20", "r", refused),
    ]);
    desk.session(&desk.projects(), &desk.repo, "a", &records);
    let (code, out, err) = desk.sessions();
    assert_eq!(code, 0, "{err}");
    let answers = out.lines().filter_map(|line| line.split_once("=> answer "));
    let answers: Vec<_> = answers.map(|(_, n)| n).collect();
    assert_eq!(answers, ["0", "1", "2", "3"], "{out}");
    assert!(out.contains("said: what does PEFLEET_DONE mean?"), "{out}");
    assert!(out.contains(" 4 failed calls"), "{out}");
}

#[test]
fn it_says_where_it_looked() {
    let desk = Desk::new();
    let (code, _, err) = desk.sessions();
    assert_eq!(code, 2, "{err}");
    assert!(
        err.contains("cannot read the directory of the sessions"),
        "{err}"
    );

    fs::create_dir(desk.projects()).unwrap();
    let (code, out, _) = desk.sessions();
    assert_eq!(code, 0);
    assert!(out.contains("no session found"), "{out}");

    let place = |name: &str| desk.dir.join(name);
    let (variable, config) = (place("variable"), place("config"));
    for (projects, text) in [
        (desk.projects(), "option"),
        (variable.clone(), "variable"),
        (config.join("projects"), "config"),
        (place("home/.claude/projects"), "home"),
    ] {
        desk.session(&projects, &desk.repo, "a", &[said("10:00", text)]);
    }
    let sub = desk.repo.join("web");
    desk.session(&desk.projects(), &sub, "b", &[said("10:00", "below")]);
    let config = ("CLAUDE_CONFIG_DIR", config.as_path());
    let variable = ("PEFLEET_TRANSCRIPT_ROOT", variable.as_path());
    let projects = desk.projects();
    let since = ["--since", SINCE];
    let option = [&since[..], &["--root", projects.to_str().unwrap()]].concat();
    let more = [&option[..], &[sub.to_str().unwrap()]].concat();
    for (args, variables, expected) in [
        (&option, vec![variable, config], vec!["option"]),
        (&more, vec![], vec!["below", "option"]),
        (&since.to_vec(), vec![variable, config], vec!["variable"]),
        (&since.to_vec(), vec![config], vec!["config"]),
        (&since.to_vec(), vec![], vec!["home"]),
    ] {
        let (code, out, err) = desk.run("sessions.sh", args, &variables);
        assert_eq!(code, 0, "{err}");
        let found = out
            .lines()
            .filter_map(|line| Some(line.split_once(" said: ")?.1));
        assert_eq!(found.collect::<Vec<_>>(), expected, "{out}");
    }
    for wrong in [
        &["--since", "2026-02-30 10:00"][..],
        &["--since", "yesterday"],
        &["--since"],
        &[],
        &["--until", SINCE],
    ] {
        assert_eq!(desk.run("sessions.sh", wrong, &[]).0, 2, "{wrong:?}");
    }
}

#[test]
fn private_things_in_a_draft_are_found() {
    let desk = Desk::new();
    let git = |args: &[&str]| run_git(&desk.repo, args);
    git(&[
        "remote",
        "add",
        "origin",
        "git@gitlab.initech.example:acme-corp/platform/api/falcon.git",
    ]);
    git(&["config", "user.name", "Müller Doering"]);
    git(&["config", "user.email", "jd@umbrella.example"]);
    let state = desk.dir.join("state");
    let goal = json!({"id": "pay-flow", "branch": "topic/payments", "resources": ["stripe-db"],
        "steps": [{"name": "work", "resources": ["staging-port"]}]});
    write(
        &state.join("queue.json"),
        &json!({"goals": [goal]}).to_string(),
    );
    // It is gone from the queue. Its ID has a sign that means something in a pattern.
    write(
        &state.join("history.jsonl"),
        "{\"goal\":\"old+goal\"}\n{\"goal\":\"né\"}\nbroken\n{\"event\":\"run\"}\n",
    );
    let look = |text: &str| {
        let draft = desk.dir.join("body.md");
        write(&draft, text);
        let args = [state.to_str().unwrap(), draft.to_str().unwrap()];
        let (code, out, err) = desk.run("private.sh", &args, &[]);
        assert_eq!(err, "");
        (code, out)
    };

    let clean = "A goal with `--after A@STEP` waits and/or is parked since 2026-12-14 10:00.\nSeen 4 times on 2 days with pefleet 0.10.0, after `/pefleet:operate` in main. See .pefleet/pipelines.\n";
    assert_eq!(look(clean), (0, String::new()));

    let key = KEY.concat();
    for (text, kind) in [
        (key.as_str(), "secret"),
        ("token=abcdefgh12", "secret"),
        ("see https://x.test/a", "URL"),
        ("see github.com/a/b", "host"),
        ("on globex.atlassian.net", "host"),
        ("cwd:/home/x", "path"),
        ("in $HOME/x", "path"),
        (r"in C:\Users\x", "path"),
        ("in PR 12", "number"),
        ("for ABC-123", "number"),
        ("AWS_SECRET_ACCESS_KEY=abcdefgh", "secret"),
        ("in /home/x/y", "path"),
        ("in `~/y`", "path"),
        ("to a@b.example", "e-mail"),
        ("ask @bob", "account"),
        ("like #12", "number"),
        ("at abc1234f", "commit"),
        ("the goal Pay-Flow.", "name: pay-flow"),
        ("on topic/payments", "name: topic/payments"),
        ("needs stripe-db", "name: stripe-db"),
        ("needs staging-port", "name: staging-port"),
        ("after old+goal", "name: old+goal"),
        ("in rocket", "name: rocket"),
        ("at ACME-corp", "name: acme-corp"),
        ("in falcon_worker", "name: falcon"),
        ("at Initech", "name: initech"),
        ("by MÜLLER", "name: Müller"),
        ("the goal né", "name: né"),
        ("by Doering", "name: Doering"),
        ("at Umbrella", "name: umbrella"),
    ] {
        let (code, out) = look(&format!("Fine.\n{text}\n"));
        assert_eq!(code, 1, "{text}");
        assert!(out.contains(&format!("body.md:2: {kind}")), "{text}: {out}");
    }

    // The last line has no end, like that of a title.
    assert!(look("pay-flow").1.contains("body.md:1: "));

    let call = |from: &Path| {
        let scripts = root().join("claude-plugin/skills/give-feedback/scripts");
        let mut command = Command::new(scripts.join("private.sh"));
        command
            .args([&state, &desk.dir.join("body.md")])
            .env("PATH", common::path())
            .current_dir(from);
        command.output().unwrap().status.code()
    };
    assert_eq!(call(&desk.repo), Some(1));
    assert_eq!(call(&desk.dir), Some(2), "it knows no names there");
    fs::remove_file(state.join("queue.json")).unwrap();
    assert_eq!(call(&desk.repo), Some(2), "it knows no goals");
}
