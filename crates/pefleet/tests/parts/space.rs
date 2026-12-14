//! Little room on a disk, with a stand-in for what the system says about its disks.

use std::path::Path;
use std::sync::Mutex;

use crate::common::{Stage, put, read};
use pefleet::drivers::disk::FileSystems;
use pefleet::drivers::{Disk, Space};
use pefleet::engine::Engine;
use serde_json::{Value, json};

const GB: u64 = 1_000_000_000;

/// For each directory that is a disk of its own, how many GB are free. Others belong to the last one, and nobody
/// knows anything about a disk without a number.
#[derive(Debug, Default)]
struct Disks(Mutex<Vec<(String, Option<u64>)>>);

impl Disks {
    fn new() -> &'static Disks {
        Box::leak(Box::default())
    }

    fn are(&self, disks: &[(&str, Option<u64>)]) {
        let disks = disks.iter().map(|(dir, free)| (dir.to_string(), *free));
        *self.0.lock().unwrap() = disks.collect();
    }
}

impl Disk for Disks {
    fn space(&self, path: &Path) -> Option<Space> {
        let disks = self.0.lock().unwrap();
        let at = disks.iter().position(|(dir, _)| path.starts_with(dir));
        let at = at.unwrap_or(disks.len() - 1);
        let free = disks[at].1? * GB;
        Some(Space {
            disk: at as u64,
            free,
        })
    }
}

fn engine(stage: &Stage, disks: &'static Disks, more: &[(&str, &str)]) -> Engine {
    let mut all = vec![("PEFLEET_MIN_FREE_GB", "5"), ("PEFLEET_WORKTREE", "0")];
    all.extend(more);
    let mut settings = stage.settings_for_rounds(&all);
    settings.disk = disks;
    Engine::new(settings)
}

fn queue(stage: &Stage) -> Value {
    serde_json::from_str(&read(&stage.queue())).unwrap()
}

/// How often the log has this
fn logged(stage: &Stage, text: &str) -> usize {
    read(&stage.home().join("pefleet.log"))
        .matches(text)
        .count()
}

#[test]
fn space_that_goes_up_and_down_is_news_once() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([{"id": "a", "prompt": "x", "status": "pending"}]),
    );
    let disks = Disks::new();
    let engine = engine(&stage, disks, &[("PEFLEET_MAX_PARALLEL", "0")]);
    for free in [4, 5, 4, 5, 7, 4, 7, 3] {
        disks.are(&[("/", Some(free))]);
        engine.tick();
    }
    assert_eq!(logged(&stage, "WARN little disk space is left"), 1);
    assert_eq!(logged(&stage, "INFO little disk space is left"), 2);
    assert_eq!(logged(&stage, "new goals can start again"), 2);
    // Nothing is written as long as it stays as it is.
    let before = read(&stage.queue());
    disks.are(&[("/", Some(2))]);
    engine.tick();
    assert_eq!(read(&stage.queue()), before);
}

#[test]
fn goals_start_if_nobody_knows_how_much_is_free() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([{"id": "a", "prompt": "x", "status": "pending"}]),
    );
    let disks = Disks::new();
    let engine = engine(&stage, disks, &[]);
    disks.are(&[("/", Some(1))]);
    engine.tick();
    assert_eq!(queue(&stage)["goals"][0]["status"], "pending");
    disks.are(&[("/", None)]);
    engine.tick();
    assert_eq!(queue(&stage)["goals"][0]["status"], "running");
}

#[test]
fn the_disks_of_the_queue_and_of_worktrees_count() {
    let stage = Stage::new();
    let done = json!({"id": "a", "prompt": "x", "status": "done", "worktree": "/done/a"});
    let gate = json!({"id": "b", "prompt": "x", "status": "gate", "worktree": "/open/b",
        "steps": [{"name": "look", "type": "gate"}]});
    let new = json!({"id": "c", "prompt": "x", "status": "pending", "cwd": "/repo/c"});
    put(&stage, &json!([done, gate, new]));
    let dir = stage.dir.display().to_string();
    let here = format!("{dir}.worktrees");
    let disks = Disks::new();
    let look = |short: &str, more: &[(&str, &str)]| {
        let mut all = vec![
            ("PEFLEET_WORKTREE", "1"),
            ("PEFLEET_MAX_PARALLEL", "0"),
            ("PEFLEET_TIDY", "0"),
        ];
        all.extend(more);
        let free = |dir: &str| Some(if dir == short { 1 } else { 100 });
        let all_of_them = [&*dir, &*here, "/done", "/open", "/repo", "/root", "/"];
        disks.are(&all_of_them.map(|dir| (dir, free(dir))));
        engine(&stage, disks, &all).tick();
        queue(&stage)["disk"]["path"].as_str().map(String::from)
    };
    let root = [("PEFLEET_WORKTREE_ROOT", "/root/of/worktrees")];
    assert_eq!(look("/done", &[]), None);
    assert_eq!(look(&dir, &[]), Some(stage.home().display().to_string()));
    assert_eq!(look("/open", &[]), Some("/open/b".into()));
    assert_eq!(look("/repo", &[]), Some("/repo/c.worktrees".into()));
    assert_eq!(look("/repo", &root), None);
    assert_eq!(look("/root", &root), Some("/root/of/worktrees".into()));
    // Nobody works in the repository in which the daemon was started.
    assert_eq!(look(&here, &[]), None);
}

#[test]
fn the_system_says_how_much_is_free() {
    let stage = Stage::new();
    let here = FileSystems.space(&stage.dir).unwrap();
    assert!(here.free > 0);
    // A directory that is still to come is on the disk of the one above it.
    let later = FileSystems.space(&stage.dir.join("not/there/yet")).unwrap();
    assert_eq!(later.disk, here.disk);
    assert!(later.free > 0);
}
