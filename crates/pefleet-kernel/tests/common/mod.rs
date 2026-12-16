//! Made-up queues for the tests, from a fixed seed

pub mod play;

use serde_json::{Value, json};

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
            if rng.chance(50) {
                step["approve_if"] = json!(["gate/one", "gate/two"][..1 + rng.below(2)]);
            }
            if rng.chance(60) {
                step["watch"] = json!(["w/one", "w/two"][..1 + rng.below(2)]);
                if rng.chance(50) {
                    step["watch_checks"] = json!(["c/one"]);
                }
            }
        } else {
            step["prompt"] = format!("do {name}").into();
            if i + 1 == count || rng.chance(50) {
                step["resources"] = json!(rng.some(&RESOURCES, 40));
            }
            if rng.chance(60) {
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
        let has_resources = step["resources"].as_array().is_some_and(|r| !r.is_empty());
        if i + 1 == count && has_resources && rng.chance(80) {
            step["past_limit"] = true.into();
        } else if rng.chance(10) {
            step["past_limit"] = false.into();
        }
        steps.push(step);
    }
    for i in 1..steps.len() {
        let is_free = steps[i]["type"] == "gate" && steps[i]["approve_if"].is_null();
        if is_free && steps[i - 1]["type"] != "gate" && rng.chance(50) {
            steps[i]["only_if_asked"] = true.into();
        }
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

/// Two goals that get to their gates soon, where nothing but the conditions and people keeps them
pub fn gated_queue(rng: &mut Rng) -> Value {
    let goal = |id: &str, rng: &mut Rng| {
        let conditions = |rng: &mut Rng| json!(["gate/one", "gate/two"][..1 + rng.below(2)]);
        let warns = json!([{"run": "c/two", "on_fail": "warn"}]);
        let checks = if rng.chance(40) { warns } else { json!([]) };
        let steps = json!([
            {"name": "impl", "prompt": "p", "checks": checks},
            {"name": "look", "type": "gate", "hold": rng.chance(50), "approve_if": conditions(rng)},
            {"name": "look-2", "type": "gate", "watch": ["w/one"], "approve_if": conditions(rng)},
            {"name": "land", "prompt": "p"},
            {"name": "watch", "type": "gate", "approve_if": conditions(rng)},
        ]);
        let count = 2 + rng.below(4);
        json!({"id": id, "prompt": "p", "status": "pending", "resources": rng.some(&RESOURCES, 20),
               "steps": steps.as_array().unwrap()[..count], "later": {"x": null}})
    };
    let goals = [goal("a", rng), goal("b", rng)];
    json!({"version": 1, "later": [1, null], "goals": goals})
}

/// Goals with steps like those of the shipped pipelines, which end with a landing
pub fn landing_queue(rng: &mut Rng) -> Value {
    let mut goals = Vec::new();
    for id in ["a", "b", "c", "d", "e", "f"] {
        let mut steps = vec![json!({"name": "impl", "prompt": "do it"})];
        if rng.chance(70) {
            steps.push(json!({"name": "suite", "prompt": "test it", "resources": ["suite"]}));
        }
        if rng.chance(80) {
            let mut gate = json!({"name": "review", "type": "gate", "hold": rng.chance(40)});
            if rng.chance(30) {
                gate["watch"] = json!(["w/one"]);
            }
            if rng.chance(30) {
                gate["approve_if"] = json!(["gate/one"]);
            }
            steps.push(gate);
        }
        if rng.chance(80) {
            steps.push(json!({"name": "land", "prompt": "land it", "resources": ["suite", "land"], "past_limit": true}));
        }
        let after_gate = steps.len() > 1 && steps[steps.len() - 2]["type"] == "gate";
        let last = steps.last_mut().unwrap();
        if after_gate && last["name"] == "land" && rng.chance(70) {
            last["gate_again_min"] = rng.pick(&[json!(1), json!("2"), json!(0.5)]).clone();
        }
        for step in steps.iter_mut().filter(|s| s["type"] != "gate") {
            if rng.chance(60) {
                step["checks"] = json!(["c/one"]);
            }
        }
        let resources = rng.some(&["db", "land"], 25);
        let goal = json!({"id": id, "prompt": "x", "cwd": "/repo", "status": "pending", "resources": resources, "steps": steps});
        goals.push(goal);
    }
    json!({"version": 1, "goals": goals, "later": [1, null]})
}
