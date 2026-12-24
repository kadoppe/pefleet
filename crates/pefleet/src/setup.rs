//! The command that prepares a new worktree. Repositories differ in what they need (installing packages,
//! generating code), so the user provides it. Here is only when and where it runs, and what a failure means.

use std::fs;
use std::path::Path;

use pefleet_kernel::json::{Map, get, text};
use pefleet_kernel::text::one_line;
use pefleet_kernel::{Fact, Goal, Queue, Stamp};
use serde_json::json;

use crate::chain::{Chain, Halt, goal_in};
use crate::drivers::git::Repo;
use crate::drivers::leftovers::{self, Marks};
use crate::drivers::program::{End, Program, Run, quoted};
use crate::engine::{Engine, now};
use crate::settings::Setup;
use crate::tidy;

impl Engine {
    /// Run the setup, if there is one and it has not succeeded in this worktree yet. Never in one that was
    /// taken over: whoever made it has prepared it. Returns the reason if it fails.
    pub fn set_up(
        &self,
        queue: Queue,
        id: &str,
        seen: &mut Stamp,
        workdir: &Path,
    ) -> Chain<(Queue, Option<String>)> {
        let settings = &self.settings;
        let goal = goal_in(&queue, id)?;
        // An empty one on the goal turns it off, also if there is one in the settings.
        let (command, from) = match goal.json().get("setup") {
            Some(own) => (text(own), "goal"),
            None => match settings.setup() {
                Setup::None => (String::new(), ""),
                Setup::Person(command) => (command, "config"),
                Setup::Project(program) => (quoted(&program), "project"),
            },
        };
        if command.is_empty() {
            return Ok((queue, None));
        }
        let adopted = get(goal.get("adopted"), "worktree");
        if !adopted.is_null() && adopted == goal.get("worktree") {
            self.log(&format!(
                "INFO {id}: this worktree was {}, so setup does not run",
                tidy::taken_over(goal)
            ));
            return Ok((queue, None));
        }
        if *get(goal.get("setup_run"), "ok") == true {
            self.log(&format!(
                "INFO {id}: setup has already succeeded in this worktree (not run again)"
            ));
            return Ok((queue, None));
        }

        if goal.writes_card() && matches!(goal.status(), pefleet_kernel::Status::Park { .. }) {
            return Ok((
                queue,
                Some("a card request cannot run the worktree setup. Write the card by hand".into()),
            ));
        }
        self.need_own_home_to_launch(id)?;
        let worktree = text(goal.get("worktree"));
        let worktree = Path::new(&worktree);
        let dir = settings.home.join("setup");
        let log = dir.join(format!("{id}.log"));
        let emptied = fs::create_dir_all(&dir).and_then(|()| fs::write(&log, ""));
        emptied.map_err(|error| format!("cannot write {}: {error}", log.display()))?;
        let shown: String = one_line(&command).chars().take(200).collect();
        let git = settings.git_for_questions();
        let repo = Repo {
            git: &git,
            dir: worktree,
        };
        let before = repo.hear_status();
        let there = leftovers::before(&repo, &left_behind(goal));
        self.log(&format!("SETUP {id}: started (from the {from}): {shown}"));
        let start = now();
        let end = Run {
            dir: Some(worktree),
            limit: settings.setup_limit,
            // It may start a server for the worker.
            keep_children: true,
            stop: settings.stop,
            ..Run::new(
                &program(&settings.home, goal, worktree, workdir),
                &["-c".into(), command.clone().into()],
                &log,
            )
        }
        .run();
        if settings.stopped() {
            return Err(Halt::Stopped);
        }
        let secs = now() - start;
        let code = match end {
            End::NoDirectory => 126,
            end => end.code(),
        };

        // Files made by the setup that git does not ignore end up in the worker's commits or block completion
        // (no uncommitted changes). This does not stop the goal, but it leaves a trace.
        let after = repo.hear_status();
        let mut dirty = Vec::new();
        if code == 0
            && let (Ok(before), Ok(after)) = (before, after)
            && before != after
        {
            dirty.extend(after.into_iter().filter(|line| !before.contains(line)));
            dirty.truncate(5);
            self.log(&format!(
                "WARN {id}: after setup the worktree has changes that git does not ignore: {}",
                dirty.join(", ")
            ));
        }
        // Also after a failure: the next run finds these files, and would take them for the work of somebody.
        let left = there.and_then(|there| leftovers::after(&repo, &there));
        let left = left.unwrap_or_else(|why| {
            self.log(&format!(
                "WARN {id}: cannot remember which files the setup has left, so they can keep the worktree: {why}"
            ));
            Marks::new()
        });
        let mut record = Map::new();
        for (key, value) in [
            ("command", json!(command)),
            ("from", json!(from)),
            ("ok", json!(code == 0)),
            ("exit", json!(code)),
            ("timed_out", json!(end == End::TimedOut)),
            ("secs", json!(secs)),
            ("at", json!(now())),
            ("log", json!(log.to_string_lossy())),
        ] {
            record.insert(key.into(), value);
        }
        if !dirty.is_empty() {
            record.insert("dirty".into(), json!(dirty));
        }
        if !left.is_empty() {
            record.insert("left".into(), json!(left));
        }
        let queue = self.learn(id, seen, Fact::Setup(record))?;
        if code == 0 {
            self.log(&format!("SETUP {id}: succeeded ({secs}s)"));
            return Ok((queue, None));
        }
        let what = if end == End::TimedOut {
            let limit = settings.setup_limit.as_secs();
            format!("setup exceeded the time limit ({limit}s) and was stopped")
        } else {
            format!("setup failed (exit code {code}, {secs}s)")
        };
        let (last, log) = (last_words(&log), log.display());
        let why = format!("{what}: {shown}. End of the output: {last}. Full output: {log}");
        Ok((queue, Some(why)))
    }
}

/// The files that the setup has left in the worktree of a goal although git does not ignore them, as they were then
pub fn left_behind(goal: &Goal) -> Marks {
    let left = get(goal.get("setup_run"), "left");
    serde_json::from_value(left.clone()).unwrap_or_default()
}

fn program(home: &Path, goal: &Goal, worktree: &Path, workdir: &Path) -> Program {
    let about = [
        ("ID", goal.id().into()),
        ("WORKTREE", worktree.into()),
        ("WORKDIR", workdir.into()),
        ("BRANCH", text(goal.get("branch")).into()),
        ("REPO", text(goal.get("repo")).into()),
    ];
    let about = about.map(|(name, value)| (format!("PEFLEET_GOAL_{name}").into(), Some(value)));
    let mut env = about.to_vec();
    env.push(("PEFLEET_HOME".into(), Some(home.into())));
    Program {
        path: "bash".into(),
        env,
        patience: None,
    }
}

/// The last lines of the output on one line
fn last_words(log: &Path) -> String {
    let output = fs::read(log).unwrap_or_default();
    let output = String::from_utf8_lossy(&output);
    let lines = output.split('\n').filter(|line| !line.trim().is_empty());
    let lines: Vec<String> = lines.map(|line| line.chars().take(160).collect()).collect();
    match &lines[lines.len().saturating_sub(3)..] {
        [] => "(none)".into(),
        last => last.join(" / "),
    }
}
