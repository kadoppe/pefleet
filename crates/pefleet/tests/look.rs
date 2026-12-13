mod common;

use std::path::PathBuf;

use common::{DAY, Session, Stage, commit, git, repository, run_git, write};
use pefleet::drivers::claude::ClaudeCode;
use pefleet::drivers::herdr::Herdr;
use pefleet::drivers::look::{Commits, Drivers, Evidence, Look, Patience, Request};
use pefleet::drivers::program::Program;
use pefleet::drivers::worktree::Worktrees;
use pefleet::drivers::{Place, Worker};
use serde_json::json;

const TOKEN: &str = "0a1b";

/// A worker pf-a under Herdr, which works in the repository `repo` on the branch main. It got its
/// request at 1000, and it is 2000 now.
struct Scene {
    stage: Stage,
    terminal: Herdr,
    harness: ClaudeCode,
    workspace: Worktrees,
    ps: Program,
    place: Place,
    dir: PathBuf,
    artifacts: Vec<PathBuf>,
    patience: Patience,
}

impl Scene {
    fn new(status: &str) -> Self {
        let stage = Stage::new();
        let dir = stage.dir.join("repo");
        repository(&dir);
        stage.agent("pf-a", &format!("{status} 1"));
        Scene {
            terminal: stage.herdr(),
            harness: ClaudeCode {
                kind: "claude".into(),
                args: String::new(),
                projects: Some(stage.dir.join("projects")),
                tail: 200,
            },
            workspace: Worktrees {
                git: git(),
                root: None,
                copy: String::new(),
                merge_after: true,
                base: "HEAD".into(),
                fetch_log: stage.dir.join("fetch.log"),
                fetch_limit: std::time::Duration::ZERO,
                stop: None,
            },
            ps: stage.fake("ps"),
            place: Place {
                pane: Some("w1:p1".into()),
                workspace: Some("w1".into()),
            },
            artifacts: vec![],
            patience: Patience {
                idle_grace: 120,
                command_limit: 1800,
                command_wait: true,
            },
            dir,
            stage,
        }
    }

    fn screen(&self, lines: &[&str]) {
        write(&self.stage.stub.join("out/pf-a"), &lines.join("\n"));
    }

    fn records(&self, session: &Session) {
        let dir = self.dir.to_str().unwrap();
        let name = dir.replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let file = self.stage.dir.join("projects").join(name).join("s.jsonl");
        write(&file, &session.text());
    }

    fn look(&self) -> Look<'_> {
        let drivers = Drivers {
            terminal: &self.terminal,
            harness: &self.harness,
            workspace: &self.workspace,
            ps: &self.ps,
        };
        let worker = Worker {
            name: "pf-a",
            place: &self.place,
        };
        let request = Request {
            id: "a",
            token: TOKEN,
            since: DAY + 1000,
            dir: &self.dir,
            known: None,
            artifacts: &self.artifacts,
            commits: Some(Commits {
                worktree: &self.dir,
                branch: "main",
                any_branch: false,
            }),
        };
        Look::new(drivers, worker, request, self.patience, DAY + 2000)
    }
}

const DONE: &str = "⏺ PEFLEET_DONE: a 0a1b";
const HUMAN: &str = "⏺ PEFLEET_NEED_HUMAN: 0a1b  which one?";

fn human(after_done: bool) -> Evidence {
    Evidence::Human {
        reason: "which one?".into(),
        after_done,
    }
}

fn done(unmet: &[&str]) -> Evidence {
    Evidence::Done {
        unmet: unmet.iter().map(|text| text.to_string()).collect(),
    }
}

#[test]
fn last_declaration_counts() {
    let s = Scene::new("idle");
    let cases: [(&[&str], Evidence); 6] = [
        (&["❯ with `a` and `0a1b`"], Evidence::Nothing),
        (
            &["⏺ PEFLEET_DONE: a ffff", "⏺ PEFLEET_NEED_HUMAN: ffff"],
            Evidence::Nothing,
        ),
        (&[DONE, "", "❯ "], done(&[])),
        (&[HUMAN], human(false)),
        (&[DONE, HUMAN], human(true)),
        (&[HUMAN, DONE], done(&[])),
    ];
    for (screen, evidence) in cases {
        s.screen(screen);
        assert_eq!(s.look().evidence(), evidence, "{screen:?}");
    }
    // Also when the agent has ended up at a dialog
    s.stage.agent("pf-a", "blocked 2");
    assert_eq!(s.look().evidence(), done(&[]));
    assert!(!s.look().free());
    s.stage.end_agent("pf-a");
    assert_eq!(s.look().evidence(), Evidence::Gone);
    assert!(!s.look().free());
}

#[test]
fn conditions_that_are_not_met() {
    let mut s = Scene::new("idle");
    s.screen(&[DONE]);
    let absolute = s.stage.dir.join("design.md");
    s.artifacts = vec!["sub/keep.txt".into(), "report.md".into(), absolute.clone()];
    run_git(&s.dir, &["switch", "-q", "-c", "elsewhere"]);
    write(&s.dir.join("draft"), "");
    let unmet = [
        format!("missing artifact: {}", s.dir.join("report.md").display()),
        format!("missing artifact: {}", absolute.display()),
        "the worktree is not on the branch of the goal (main) but on elsewhere".into(),
        "uncommitted changes: 1".into(),
    ];
    let unmet = unmet.each_ref().map(String::as_str);
    assert_eq!(s.look().evidence(), done(&unmet));

    run_git(&s.dir, &["switch", "-q", "--detach"]);
    commit(&s.dir, "draft");
    commit(&s.dir, "report.md");
    write(&absolute, "");
    let unmet = ["the worktree is not on any branch (detached HEAD)"];
    assert_eq!(s.look().evidence(), done(&unmet));
}

#[test]
fn busy_worker_is_left_alone_until_it_shows_no_sign_of_work() {
    let s = Scene::new("working");
    s.screen(&[DONE]);
    let request = || Session::new(1000, TOKEN);
    let busy = [
        ("no record", None),
        ("a moment ago", Some(request().says(1900, "still here"))),
        (
            "a call",
            Some(request().calls(1001, "t1", "Bash", json!({}))),
        ),
        (
            "in the background",
            Some(request().answers(1001, "t1", json!({"backgroundTaskId": "b1"}))),
        ),
    ];
    for (what, session) in busy {
        if let Some(session) = session {
            s.records(&session);
        }
        let look = s.look();
        assert!(!look.settled() && !look.free(), "{what}");
        assert_eq!(look.evidence(), Evidence::Busy, "{what}");
    }
    assert_eq!(s.stage.count("calls.log", "agent read"), 0);
    s.records(&request().says(1100, "that was all"));
    assert_eq!(s.look().quiet().unwrap().secs, 900);
    assert!(s.look().settled() && s.look().free());
    assert_eq!(s.look().evidence(), done(&[]));
}

#[test]
fn silence_counts_from_the_request() {
    let s = Scene::new("idle");
    assert_eq!(s.look().quiet(), None);
    s.records(&Session::new(10, TOKEN));
    assert_eq!(s.look().quiet().unwrap().secs, 1000);
    s.records(&Session::new(2500, TOKEN));
    assert_eq!(s.look().quiet().unwrap().secs, 0, "a clock that is ahead");
}

#[test]
fn declaration_waits_for_an_agent_in_the_background() {
    let mut s = Scene::new("idle");
    s.screen(&[DONE]);
    s.records(&Session::new(1000, TOKEN).answers(
        1001,
        "t1",
        json!({"isAsync": true, "agentId": "g1"}),
    ));
    assert_eq!(s.look().evidence(), Evidence::AgentRunning);
    assert_eq!(
        s.look().waiting().as_deref(),
        Some("an agent in the background")
    );
    assert!(!s.look().free());
    s.patience.command_limit = 900;
    assert_eq!(s.look().evidence(), done(&[]), "it is taken for lost");
    s.patience.command_limit = 0;
    assert_eq!(s.look().evidence(), Evidence::AgentRunning);
    s.patience.command_wait = false;
    assert_eq!(s.look().evidence(), done(&[]));
    assert_eq!(s.look().waiting(), None);
}

#[test]
fn waiting_needs_a_call_and_a_process() {
    let mut s = Scene::new("working");
    let request = || Session::new(1000, TOKEN);
    let call = request().calls(1001, "t1", "Bash", json!({}));
    s.records(&call);
    s.stage.processes("w1:p1", Some("S"));
    assert_eq!(s.look().waiting().as_deref(), Some("Bash"));
    for ended in [Some("Z"), None] {
        s.stage.processes("w1:p1", ended);
        assert_eq!(s.look().waiting(), None, "only helpers are alive");
    }
    s.stage.processes("w1:p1", Some("S"));
    s.records(&request().answers(1001, "t1", json!({"backgroundTaskId": "b1"})));
    assert_eq!(s.look().waiting().as_deref(), Some("in the background"));
    s.records(&call.answers(1002, "t1", json!({})));
    assert_eq!(s.look().waiting(), None, "the call has its result");

    s.records(&request().calls(1001, "t1", "Bash", json!({})));
    s.ps = Program::new("/nonexistent/ps");
    assert_eq!(s.look().waiting(), None, "the processes are unknown");
}

#[test]
fn request_that_arrived_is_on_the_screen_or_in_the_record() {
    let s = Scene::new("idle");
    s.screen(&["❯ with `a` and `ffff`"]);
    assert!(!s.look().shows_request());
    s.screen(&["❯ with `a` and `0a1b`"]);
    assert!(s.look().shows_request());
    s.screen(&[]);
    s.records(&Session::new(1000, TOKEN));
    assert!(s.look().shows_request());
}
