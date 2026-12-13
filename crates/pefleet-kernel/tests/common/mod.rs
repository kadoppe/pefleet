//! Made-up queues for the tests, from a fixed seed
#![allow(dead_code)] // each test uses a part of this

pub mod play;

use serde_json::{Map, Value, json};

/// splitmix64
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// A number below `n`
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    pub fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
    pub fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.below(from.len())]
    }
    /// Each of the values with the same probability
    pub fn some(&mut self, from: &[&str], percent: usize) -> Vec<String> {
        let chosen = from.iter().filter(|_| self.chance(percent));
        chosen.map(|s| s.to_string()).collect()
    }
}

pub const NOW: i64 = 100_000;
const IDS: [&str; 5] = ["a", "b", "c", "d", "e"];
const RESOURCES: [&str; 3] = ["db", "port", "api"];

fn steps(rng: &mut Rng) -> Value {
    let names = ["design", "review", "impl", "try", "land"];
    let count = 1 + rng.below(4);
    let mut steps = Vec::new();
    for (i, name) in names.iter().take(count).enumerate() {
        let gate = i > 0 && rng.chance(50);
        let mut step = json!({"name": name});
        if gate {
            step["type"] = "gate".into();
            if rng.chance(50) {
                step["hold"] = (*rng.pick(&[true, true, false])).into();
            }
            if rng.chance(50) {
                step["note"] = "have a look".into();
            }
            if rng.chance(60) {
                step["watch"] = json!(["w/one", "w/two"][..1 + rng.below(2)]);
                if rng.chance(50) {
                    step["watch_checks"] = json!(["c/one"]);
                }
            }
        } else {
            step["prompt"] = format!("do {name}").into();
            if rng.chance(50) {
                step["resources"] = json!(rng.some(&RESOURCES, 40));
            }
            if rng.chance(35) {
                step["checks"] = rng
                    .pick(&[
                        json!(["c/one"]),
                        json!(["c/one", {"run": "c/two", "on_fail": "warn"}]),
                        json!([{"run": "c/two", "on_fail": "park", "later": 1}]),
                        json!([]),
                    ])
                    .clone();
            }
            for key in ["push", "any_branch"] {
                if rng.chance(20) {
                    step[key] = rng.pick(&[json!(true), json!(false), Value::Null]).clone();
                }
            }
            if rng.chance(30) {
                step["timeout_min"] = rng.pick(&[json!(0), json!(5), Value::Null]).clone();
            }
            if rng.chance(30) {
                step["done_when"] = json!({"artifacts": ["notes.md"]});
            }
            if rng.chance(10) {
                step["type"] = "agent".into();
            }
        }
        if rng.chance(20) {
            step["later"] = json!({"unknown": [null, 0]});
        }
        steps.push(step);
    }
    Value::Array(steps)
}

/// Goals that have not started, without problems
pub fn pending_queue(rng: &mut Rng) -> Value {
    let mut goals: Vec<Value> = Vec::new();
    for id in &IDS[..2 + rng.below(4)] {
        let mut goal =
            json!({"id": id, "prompt": format!("goal {id}"), "cwd": "/repo", "status": "pending"});
        if rng.chance(70) {
            goal["steps"] = steps(rng);
        } else if rng.chance(30) {
            goal["steps"] = rng.pick(&[Value::Null, Value::Null]).clone();
        }
        if rng.chance(60) {
            goal["resources"] = json!(rng.some(&RESOURCES, 35));
        }
        if rng.chance(30) {
            goal["timeout_min"] = rng.pick(&[json!(0), json!(90), Value::Null]).clone();
        }
        if rng.chance(20) {
            goal["done_when"] = rng
                .pick(&[json!({"artifacts": ["out.md"]}), json!({}), Value::Null])
                .clone();
        }
        if rng.chance(45) && !goals.is_empty() {
            let mut after = Vec::new();
            for target in &goals {
                if !rng.chance(40) {
                    continue;
                }
                let name = target["id"].as_str().unwrap();
                let count = target["steps"].as_array().map_or(0, Vec::len);
                if count > 1 && rng.chance(60) {
                    let step = &target["steps"][1 + rng.below(count - 1)]["name"];
                    after.push(format!("{name}@{}", step.as_str().unwrap()));
                } else {
                    after.push(name.to_string());
                }
            }
            goal["after"] = json!(after);
        }
        if rng.chance(30) {
            goal["later"] = json!({"unknown": {"deep": null}});
        }
        goals.push(goal);
    }
    json!({"version": 1, "goals": goals, "later": [1, null]})
}

/// Goals in any state. Not all of these can come about, but `pefleet.sh` has an answer for each.
pub fn any_queue(rng: &mut Rng) -> Value {
    let mut queue = pending_queue(rng);
    for goal in queue["goals"].as_array_mut().unwrap() {
        let goal = goal.as_object_mut().unwrap();
        any_state(rng, goal);
    }
    queue
}

fn any_state(rng: &mut Rng, goal: &mut Map<String, Value>) {
    let steps = goal.get("steps").and_then(Value::as_array).cloned();
    let steps = steps.unwrap_or(vec![json!({"name": "main"})]);
    let gates: Vec<usize> = (0..steps.len())
        .filter(|i| steps[*i]["type"] == "gate")
        .collect();
    let work: Vec<usize> = (0..steps.len())
        .filter(|i| steps[*i]["type"] != "gate")
        .collect();
    let weighted = [
        "pending",
        "waiting",
        "waiting",
        "launching",
        "running",
        "running",
        "gate",
        "gate",
        "gate",
        "park",
        "park",
        "done",
        "done",
        "verifying",
    ];
    let mut status = *rng.pick(&weighted);
    if status == "verifying" && rng.chance(70) || status == "gate" && gates.is_empty() {
        status = "running";
    }
    goal.insert("status".into(), status.into());
    let mut set = |key: &str, value: Value| goal.insert(key.into(), value);

    let step = match status {
        "pending" => 0,
        "gate" => *rng.pick(&gates),
        "done" if rng.chance(80) => steps.len() - 1,
        _ => *rng.pick(&work),
    };
    if step > 0 || rng.chance(20) {
        set("step", step.into());
    } else if rng.chance(20) {
        set("step", Value::Null);
    }
    if status == "pending" && rng.chance(70) {
        return;
    }
    let name = steps[step]["name"].clone();
    let before = |rng: &mut Rng| json!(NOW - rng.below(2000) as i64);

    if status == "waiting" && rng.chance(70) {
        set("reserved", rng.chance(60).into());
    }
    if rng.chance(85) {
        set("token", format!("{:08x}", rng.next() as u32).into());
        set("started_at", before(rng));
    }
    match rng.below(4) {
        0 => {}
        1 => _ = set("prompted_step", Value::Null),
        2 => _ = set("prompted_step", 0.into()),
        _ => _ = set("prompted_step", step.into()),
    }
    for key in [
        "nudges",
        "idle_since",
        "nudged_at",
        "watched_at",
        "done_ready_at",
    ] {
        if rng.chance(40) {
            let value = match key {
                "nudges" => json!(rng.below(2)),
                "watched_at" => json!(NOW - *rng.pick(&[0, 599, 600, 601, 5000])),
                _ => before(rng),
            };
            set(
                key,
                rng.pick(&[value.clone(), value, json!(0), Value::Null])
                    .clone(),
            );
        }
    }
    if rng.chance(20) {
        set("command_wait", "Bash".into());
    }
    if status == "gate" || rng.chance(10) {
        set("gate_since", before(rng));
    }
    if status == "park" || rng.chance(5) {
        set("park_reason", "something".into());
        set("parked_at", before(rng));
        if rng.chance(30) {
            set("parked_by", "check".into());
        }
    }
    if rng.chance(60) {
        set("workdir", "/w".into());
        set("worktree", format!("/w/{}", rng.below(1000)).into());
        set("repo", "/repo".into());
        if rng.chance(50) {
            set("workspace", "ws".into());
        }
    }
    if rng.chance(10) {
        set("cleaning", "/w".into());
    }
    if rng.chance(15) {
        set("adopted", json!({"at": 1, "worktree": "/w"}));
    }
    if rng.chance(20) {
        set("branch", "me/work".into());
    }
    if rng.chance(30) {
        let mut attempts = Map::new();
        attempts.insert(name.as_str().unwrap().into(), 2.into());
        set("attempts", attempts.into());
        set("reached", json!({"review": {"at": 1, "commit": "aaa"}}));
        set(
            "check_state",
            json!({"c/one": {"sent": true}, "c/two": {"waits": 2}}),
        );
    }
    if rng.chance(30) {
        set(
            "warnings",
            rng.pick(&[
                json!([]),
                json!([{"step": name, "check": "c/two", "text": "x", "at": 1}, {"step": "design", "check": "c/one"}]),
                Value::Null,
            ])
            .clone(),
        );
    }
    if rng.chance(30) {
        set(
            "feedback",
            json!([{"step": name, "from": "review", "text": "again", "at": 1, "later": 0},
                   {"step": "design", "text": "old", "delivered_at": 5}, {"step": name, "delivered_at": null}]),
        );
        set("approvals", json!([{"gate": "review", "at": 1}]));
    }
    if rng.chance(30) {
        set("errand_wait", true.into());
    }
    if rng.chance(30) {
        set(
            "watching",
            json!({"w/two": {"note": "n", "told": ["person"], "later": 1}, "w/one": {"note": "m"}}),
        );
    }
    let mut errands = Vec::new();
    if rng.chance(30) {
        errands.push(
            json!({"key": "k1", "watcher": "w/one", "result": "done", "told": rng.chance(50)}),
        );
    }
    let watched = gates
        .iter()
        .any(|i| *i <= step && !steps[*i]["watch"].is_null());
    if matches!(status, "gate" | "done") && watched && rng.chance(40) {
        let sent = rng.pick(&[Value::Null, json!(NOW - 10)]).clone();
        errands.push(json!({"key": "k2", "watcher": "w/one", "gate": "review", "at": NOW - 20}));
        set(
            "errand",
            json!({"watcher": "w/one", "key": "k2", "text": "fix it", "at": NOW - 20, "sender": 7, "sent_at": sent}),
        );
        set("workdir", "/w".into());
    }
    if !errands.is_empty() {
        set("errands", errands.into());
    }
}
