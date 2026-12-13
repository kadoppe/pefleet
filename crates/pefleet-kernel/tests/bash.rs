//! Compares the kernel with `pefleet.sh`. The definitions in `JQ_DEFS`, and the other filters that write the
//! queue, get the same queues as the kernel and have to give the same answers.
//!
//! This goes away together with `pefleet.sh`.

mod common;

use common::play::Player;
use common::{NOW, Rng, any_queue, pending_queue};
use pefleet_kernel::json::same;
use pefleet_kernel::problems::{branch_clashes, problems};
use pefleet_kernel::*;
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

const SEED: u64 = 1;
const COMMIT: &str = "c0ffee";
const TOKEN: &str = "new-token";

/// What both sides are asked about one queue
#[derive(Default)]
struct Case {
    queue: Value,
    config: Config,
    /// A name for each question, the question as a jq program, and the answer of the kernel
    asked: Vec<(String, String, Value)>,
}

impl Case {
    fn ask(&mut self, name: impl Into<String>, program: impl Into<String>, answer: Value) {
        self.asked.push((name.into(), program.into(), answer));
    }

    /// Compare the queue after an event with the queue after a filter.
    fn event(&mut self, event: Event, program: impl Into<String>) {
        let queue = Queue::from_json(self.queue.clone()).unwrap();
        let name = serde_json::to_string(&event).unwrap();
        let answer = match decide(&queue, &event, &self.config, NOW) {
            Ok(decision) => decision.queue.to_json(),
            Err(refusal) => json!({"refused": refusal.text}),
        };
        self.ask(name, program, answer);
    }
}

#[test]
fn same_answers_as_pefleet_sh() {
    let mut rng = Rng(SEED);
    let mut cases = Vec::new();
    for _ in 0..250 {
        let queue = any_queue(&mut rng);
        cases.push(case(&mut rng, queue));
    }
    for queue in &cases {
        assert_eq!(problems(&queue.queue), Ok(vec![]), "{}", queue.queue);
    }
    // Several goals whose watchers are due, in any order
    for _ in 0..10 {
        let goals = ["a", "b", "c"].map(|id| {
            let watched_at = NOW - 600 - rng.below(1000) as i64;
            json!({"id": id, "prompt": "p", "cwd": "/repo", "status": "gate", "step": 1, "watched_at": watched_at,
                   "workdir": "/w", "token": id, "steps": [{"name": "impl", "prompt": "p"},
                   {"name": "review", "type": "gate", "watch": ["w/one"]}]})
        });
        cases.push(case(&mut rng, json!({"version": 1, "goals": goals})));
    }
    // States that really come about
    for seed in 0..25 {
        let mut player = Player::new(1000 + seed);
        for _ in 0..5 {
            for _ in 0..12 {
                player.turn();
            }
            cases.push(case(&mut rng, player.queue.to_json()));
        }
    }
    for _ in 0..500 {
        let mut queue = pending_queue(&mut rng);
        damage(&mut rng, &mut queue);
        if let Ok(loaded) = Queue::from_json(queue.clone()) {
            assert_eq!(loaded.to_json(), queue);
        }
        let mut case = Case {
            queue,
            ..Case::default()
        };
        ask_for_problems(&mut case);
        cases.push(case);
    }
    compare(&cases);
}

fn ask_for_problems(case: &mut Case) {
    let answer = problems(&case.queue).map_or(json!({"error": true}), |found| json!(found));
    case.ask("problems", "problems", answer);
}

fn case(rng: &mut Rng, queue: Value) -> Case {
    let config = Config {
        park_holds: rng.chance(60),
        max_parallel: 1 + rng.below(4),
        max_errands: 1 + rng.below(2),
        watch_secs: 600,
        ..Config::default()
    };
    let mut case = Case {
        queue,
        config,
        asked: Vec::new(),
    };
    ask_for_problems(&mut case);
    let clashes = branch_clashes(&case.queue, "pefleet/");
    case.ask(
        "branch_clashes",
        r#"branch_clashes("pefleet/")"#,
        json!(clashes),
    );
    ask_for_views(&mut case);
    let queue = Queue::from_json(case.queue.clone()).unwrap();
    assert!(same(&queue.to_json(), &case.queue));

    let start = r#"if active >= $max_parallel then . else (claimable($ph) | .[0].id // empty) as $id | claim($id; $now) end"#;
    let start = format!("({start}) // .");
    case.event(Event::Start {}, start);
    for goal in queue.goals() {
        ask_for_changes(&mut case, goal);
    }
    let ids = [0, 1, 2];
    let adopt = adoption(*rng.pick(&ids), rng.chance(50));
    case.event(adopt.0, adopt.1);
    case
}

/// Everything that can be asked without changing the queue
fn ask_for_views(case: &mut Case) {
    let queue = Queue::from_json(case.queue.clone()).unwrap();
    let (config, ph) = (&case.config, case.config.park_holds);
    let ids = |goals: Vec<&Goal>| goals.iter().map(|g| g.id().to_string()).collect::<Vec<_>>();
    let outlook = queue.outlook(config);
    let outlook = format!(
        "{} {} {}",
        outlook.busy, outlook.waiting_for_a_person, outlook.summary
    );
    let views = json!({
        "active": queue.active(),
        "claimable": ids(queue.claimable(ph)),
        "done": queue.done_ids(),
        "outlook": outlook,
        "watch_order": queue.watch_order(config, NOW),
    });
    let program = "{active: active, claimable: (claimable($ph) | map(.id)), done: done_ids, outlook: outlook($ph),
        watch_order: (. as $q | [[.goals[] | select(look_due($q; $ph; $max; $now; $secs))] | sort_by(.watched_at // 0) | .[].id])}";
    let goals: Vec<Value> = queue
        .goals()
        .iter()
        .map(|g| {
            json!({
                "holds": g.holds(ph),
                "held": queue.held_except(g.id(), ph),
                "needs": g.needs(),
                "after_work": g.needs_after_work(),
                "waiting_on": queue.waiting_on(g, ph),
                "unmet": queue.unmet_after(g),
                "duty": g.duty(),
                "watchers": g.watchers(),
                "label": g.step_label(),
                "warned": g.warned(),
                "may_stray": g.may_stray(),
                "blockers": queue.errand_blockers(g, config),
                "due": queue.look_due(g, config, NOW),
                "seen": g.key_seen("k1"),
                "feedback": g.pending_feedback(),
                "stamp": g.stamp(),
            })
        })
        .collect();
    let goal_program = ". as $q | [.goals[] | .id as $id | {holds: holds($ph), held: ($q | held_except($id; $ph)), needs: needs,
        after_work: needs_after_work, waiting_on: waiting_on($q; $ph), unmet: unmet_after($q), duty: duty, watchers: watchers,
        label: step_label, warned: warned, may_stray: may_stray, blockers: errand_blockers($q; $ph; $max),
        due: look_due($q; $ph; $max; $now; $secs), seen: key_seen(\"k1\"), feedback: pending_feedback,
        stamp: [.status, .token, .step, .marked_by_human_at, .workdir, .errand != null]}]";
    case.ask("the queue", program, views);
    case.ask("each goal", goal_program, json!(goals));
}

/// What can happen to a goal in its state
fn ask_for_changes(case: &mut Case, goal: &Goal) {
    let id = goal.id().to_string();
    let seen = goal.stamp();
    let token = TOKEN.to_string();
    // A filter on the goal, as with goal_if
    let on_goal =
        |filter: &str| format!(r#". as $q | (.goals[] | select(.id == "{id}")) |= ({filter})"#);
    let park = |why: &str, by: &str| format!(r#"park("{id}"; "{why}"; "{by}"; $now)"#);
    let give_up = |why: &str, by: &str| match goal.has_errand() {
        true => on_goal(&format!(r#"give_up("{why}"; $now)"#)),
        false => park(why, by),
    };
    let sent = format!(r#"(.goals[] | select(.id == "{id}")).prompt_sends = 1"#);
    let idle = |screen: Screen| Facts {
        worker: Some(Worker::Idle),
        record: Some(Record::None),
        screen: Some(screen),
        unmet: Some(Vec::new()),
        commit: Some(COMMIT.into()),
        commands: None,
    };
    let observed = |facts| Event::Observed {
        goal: id.clone(),
        seen: seen.clone(),
        facts,
        token: token.clone(),
    };
    let gone = Facts {
        worker: Some(Worker::Gone),
        ..Facts::default()
    };
    let delivered = |what| Event::Delivered {
        goal: id.clone(),
        seen: seen.clone(),
        what,
        sends: 1,
    };

    for (event, status) in [
        (Event::Finish { goal: id.clone() }, "done"),
        (Event::Reset { goal: id.clone() }, "pending"),
    ] {
        case.event(event, format!(r#"mark("{id}"; "{status}"; $now)"#));
    }

    if goal.is_busy() {
        case.event(
            observed(gone.clone()),
            give_up(&format!("the worker is gone (pf-{id})"), ""),
        );
        let complete = match goal.has_errand() {
            true => format!(r#"errand_done("{id}"; "{COMMIT}"; $now)"#),
            false => {
                format!(r#"advance("{id}"; $ph; $now) | mark_reached("{id}"; "{COMMIT}"; $now)"#)
            }
        };
        let checks = goal.duty().checks.as_array().unwrap().len();
        if checks == 0 {
            case.event(observed(idle(Screen::Done)), complete);
        } else {
            let last = checks - 1;
            let duty = goal.duty();
            let (name, warns) = duty.check(last).unwrap();
            let answered = |answer| Event::CheckAnswered {
                goal: id.clone(),
                seen: seen.clone(),
                index: last,
                name: name.into(),
                answer,
                message: "look".into(),
                token: token.clone(),
                commit: COMMIT.into(),
            };
            let reset = format!(
                r#"(if (.goals[] | select(.id == "{id}") | .check_state["{name}"].waits // 0) == 0 then . else answered("{id}"; "{name}") end)"#
            );
            case.event(answered(Answer::Fine), format!("{reset} | {complete}"));
            let again = match warns {
                true => {
                    format!(r#"warning("{id}"; "{name}"; "look"; $now) | {reset} | {complete}"#)
                }
                false => give_up(&format!("the check {name} still fails: look "), "check"),
            };
            case.event(
                answered(Answer::Fix),
                format!(
                    r#"if (.goals[] | select(.id == "{id}") | .check_state["{name}"].sent == true) then {again} else fix("{id}"; "{TOKEN}"; "{name}") end"#
                ),
            );
            case.event(
                answered(Answer::Later),
                format!(r#"later("{id}"; "{name}")"#),
            );
            case.event(
                answered(Answer::Person),
                give_up(&format!("the check {name} needs a person: look "), "check"),
            );
        }
        // It declared completion too early, or asks a person.
        let early = Facts {
            unmet: Some(vec!["x".into()]),
            ..idle(Screen::Done)
        };
        let why = "declared completion without meeting the conditions: x ";
        let nudge = format!(
            r#"nudge("{id}"; $now) | (.goals[] | select(.id == "{id}")).token = "{TOKEN}""#
        );
        case.event(
            observed(early),
            format!(
                r#"if (.goals[] | select(.id == "{id}") | .nudges // 0) >= 1 then {} else {nudge} end"#,
                give_up(why, "")
            ),
        );
        let human = Screen::Human {
            human: "which one?".into(),
            after_done: false,
        };
        case.event(
            observed(idle(human)),
            give_up("needs a human decision: which one?", ""),
        );
        case.event(delivered(What::Nudge), sent.clone());
    }

    match goal.status() {
        Status::Launching => {
            let event = Event::Launched {
                goal: id.clone(),
                seen: seen.clone(),
                token: token.clone(),
            };
            let lost = goal.get("worktree").is_null() && !goal.get("adopted").is_null();
            if !lost {
                case.event(
                    event,
                    format!(r#"start_step("{id}"; "{TOKEN}"; "pf-{id}")"#),
                );
            }
            case.event(
                delivered(What::Step),
                format!(r#"{sent} | step_started("{id}"; $now)"#),
            );
            case.event(
                delivered(What::CarryOn),
                format!(r#"{sent} | carried_on("{id}"; $now)"#),
            );
            let reason = "no room".to_string();
            let failed = Event::LaunchFailed {
                goal: id.clone(),
                seen: seen.clone(),
                reason,
            };
            case.event(failed, park("no room", ""));
        }
        Status::Gate { errand, .. } => {
            let by = Origin {
                source: "human".into(),
                via: "cli".into(),
            };
            let jq_by = r#"{source: "human", via: "cli"}"#;
            if errand.is_none() {
                case.event(
                    Event::Approve { goal: id.clone(), seen: Some(seen.clone()), by: by.clone(), stop: None, commit: COMMIT.into() },
                    format!(r#"approve("{id}"; $ph; $now; {jq_by}) | mark_reached("{id}"; "{COMMIT}"; $now)"#),
                );
            }
            for to in goal.agent_idxs_before(goal.step_idx()) {
                let name = goal.step(to).unwrap().name();
                case.event(
                    Event::Reject {
                        goal: id.clone(),
                        text: "again".into(),
                        to: Some(name),
                        by: by.clone(),
                        stop: None,
                    },
                    format!(r#"reject("{id}"; {to}; "again"; $ph; $now; {jq_by})"#),
                );
            }
        }
        Status::Park { by: from, .. } => ask_for_park(case, goal, from == status::ParkedBy::Check),
        _ => {}
    }

    if goal.has_errand() && !goal.errand_sent() {
        case.event(
            delivered(What::Errand),
            format!(r#"{sent} | errand_sent("{id}"; $now)"#),
        );
        let recovered = |arrived| Event::Recovered {
            goal: id.clone(),
            seen: seen.clone(),
            sender_alive: false,
            arrived: Some(arrived),
        };
        case.event(recovered(true), format!(r#"errand_sent("{id}"; $now)"#));
        let why = "pefleet stopped while it sent the errand (it may or may not have arrived)";
        case.event(recovered(false), give_up(why, ""));
    }

    if !goal.has_errand() && !goal.watchers().is_empty() {
        let facts = idle(Screen::Nothing);
        let look = Event::Look {
            goal: id.clone(),
            seen: seen.clone(),
            facts: facts.clone(),
        };
        let due = "if look_due($q; $ph; $max; $now; $secs) then looked($now) else . end";
        case.event(look, on_goal(due));
        let name = goal.watchers()[0].clone();
        let answered = |answer, message: &str| Event::WatchAnswered {
            goal: id.clone(),
            seen: seen.clone(),
            index: 0,
            name: name.clone(),
            waited: false,
            answer,
            message: message.into(),
            body_error: None,
            facts: facts.clone(),
            token: token.clone(),
            sender: 9,
        };
        case.event(
            answered(Answer::Fix, " new key \n\nfix it\nsoon\n"),
            on_goal(&format!(
                r#"if errand_possible($q; "new key"; $ph; $max) then send_errand("{name}"; "new key"; "\nfix it\nsoon"; $now; 9; "{TOKEN}") else .errand_wait = true end"#
            )),
        );
        case.event(
            answered(Answer::Person, "what now?"),
            on_goal(&format!(
                r#"if told("{name}"; "person") then tell("{name}"; "person"; "what now? ") else .watching["{name}"].note = "what now? " end"#
            )),
        );
        case.event(
            answered(Answer::Fine, ""),
            on_goal(&format!(r#"del(.watching["{name}"])"#)),
        );
    }

    if matches!(goal.status(), Status::Done { errand: None, .. }) && goal.text("worktree").is_some()
    {
        case.event(Event::Clean { goal: id.clone() }, on_goal("cleaning"));
        let cleaned = |removed| Event::Cleaned {
            goal: id.clone(),
            removed,
        };
        case.event(cleaned(true), format!(r#"cleaned("{id}"; $now)"#));
        case.event(
            cleaned(false),
            on_goal("if .cleaning != null then kept else . end"),
        );
    }
}

fn ask_for_park(case: &mut Case, goal: &Goal, by_check: bool) {
    let id = goal.id().to_string();
    let seen = goal.stamp();
    let by = Origin {
        source: "tool".into(),
        via: "cli".into(),
    };
    if let Some(to) = goal.agent_idxs_before(goal.step_idx()).pop() {
        case.event(
            Event::Reject {
                goal: id.clone(),
                text: "again".into(),
                to: None,
                by,
                stop: None,
            },
            format!(r#"reject("{id}"; {to}; "again"; $ph; $now; {{source: "tool", via: "cli"}})"#),
        );
    }
    let resume = |alive| Event::Continue {
        goal: id.clone(),
        text: String::new(),
        alive,
        token: TOKEN.into(),
    };
    case.event(
        resume(false),
        match goal.step_idx() {
            0 => format!(r#"mark("{id}"; "pending"; $now)"#),
            _ => format!(r#"without_worker("{id}")"#),
        },
    );
    let lost = goal.get("worktree").is_null() && !goal.get("adopted").is_null();
    if !lost {
        let on_goal = format!(r#".goals[] | select(.id == "{id}")"#);
        case.event(
            resume(true),
            format!(
                r#". as $q | resume("{id}"; $ph) | if ({on_goal} | .status) != "launching"
                then {{refused: "{id} needs resources that another goal holds (\($q | {on_goal} | waiting_on($q; $ph) | join(","))). Try again when they are free"}}
                elif ({on_goal} | whole_request) then start_step("{id}"; "{TOKEN}"; "pf-{id}") else carry_on("{id}"; "{TOKEN}") end"#
            ),
        );
    }

    let given = goal.text("token").is_some() && goal.get("prompted_step") == goal.step_idx();
    if given {
        let facts = Facts {
            worker: Some(Worker::Idle),
            record: Some(Record::None),
            screen: Some(Screen::Done),
            unmet: Some(Vec::new()),
            commit: Some(COMMIT.into()),
            commands: None,
        };
        let duty = goal.duty();
        let checks = (0..)
            .map_while(|i| duty.check(i))
            .map(|(name, _)| event::CheckResult {
                name: name.into(),
                answer: Answer::Fine,
                message: String::new(),
            });
        case.event(
            Event::Accept {
                goal: id.clone(),
                seen: Some(seen.clone()),
                facts: facts.clone(),
                checks: checks.collect(),
            },
            format!(r#"accept("{id}"; $ph; "{COMMIT}"; $now)"#),
        );
        let was_ready = goal.int("done_ready_at") != 0;
        let program = match by_check || was_ready {
            true => ".".into(),
            false => format!(r#"ready("{id}"; $now)"#),
        };
        case.event(
            Event::Observed {
                goal: id,
                seen,
                facts,
                token: TOKEN.into(),
            },
            program,
        );
    }
}

/// Work that is taken over at one of three steps, next to the goals that are there
fn adoption(at: usize, parked: bool) -> (Event, String) {
    let goal = json!({
        "id": "new", "prompt": "p", "cwd": "/elsewhere", "resources": ["db"], "branch": "other",
        "worktree": "/elsewhere/w", "workdir": "/elsewhere/w",
        "steps": [{"name": "impl", "prompt": "p"}, {"name": "review", "type": "gate", "hold": true},
                  {"name": "land", "prompt": "p", "resources": ["port"]}],
    });
    let reason = if parked { "look first" } else { "" };
    let asked = r#"[{"watcher": "w/one", "key": "b"}, {"watcher": "w/one", "key": "a"}, {"watcher": "w/two", "key": "b"}]"#;
    let program = format!(
        r#"({goal} | .adopted = {{at: $now, worktree: .worktree}} | adopted({at}; "{COMMIT}"; "{reason}"; {asked}; $now)) as $g
        | (.goals += [$g] | problems) as $problems
        | (held_except($g.id; $ph) as $h | $g | holds($ph) | map(select(IN($h[]))) | join(", ")) as $held
        | if $problems != [] then {{refused: ($problems | join("\n"))}} elif $held == "" then .goals += [$g] else {{refused: "another goal holds resources that new would hold from now on: \($held)"}} end"#
    );
    let event = Event::Adopt {
        goal: goal.as_object().unwrap().clone(),
        at,
        commit: COMMIT.into(),
        park: parked.then(|| reason.into()),
        asked: serde_json::from_str(asked).unwrap(),
        agent: None,
        uses_place: None,
        uses_branch: None,
    };
    (event, program)
}

/// Break one thing in a queue.
fn damage(rng: &mut Rng, queue: &mut Value) {
    let goals = queue["goals"].as_array().unwrap().len();
    let i = rng.below(goals);
    let values = [
        json!(null),
        json!(false),
        json!(true),
        json!(0),
        json!(3),
        json!(""),
        json!("a"),
        json!("Bad One"),
        json!("../x"),
        json!("a@nowhere"),
        json!("a@design"),
        json!("a@b@c"),
        json!([]),
        json!([1]),
        json!(["a", "a"]),
        json!(["zzz"]),
        json!(["x/../y", ".git/x", "/abs", "", "ok"]),
        json!({}),
        json!({"run": "x"}),
        json!([{"run": "c/one", "on_fail": "stop"}]),
        json!(["Bad Name", "ok/name", {"run": 1.5, "b": 1, "a": 2}]),
        json!([null]),
        json!("gate"),
        json!("e@impl"),
        json!(["e"]),
        json!(["a"]),
        json!(["a@design", "b@review", "c@nowhere", "b@"]),
        json!("line\n"),
    ];
    let value = rng.pick(&values).clone();
    let goal = &mut queue["goals"][i];
    let steps = goal["steps"].as_array().map_or(0, Vec::len);
    if steps > 0 && rng.chance(55) {
        let keys = [
            "name",
            "type",
            "prompt",
            "prompt_file",
            "checks",
            "watch",
            "watch_checks",
            "push",
            "any_branch",
        ];
        let step = rng.below(steps);
        if rng.chance(15) {
            goal["steps"][step]["prompt_file"] = "x.md".into();
            goal["steps"][step]["checks"] = json!(["Bad"]);
        }
        goal["steps"][step][*rng.pick(&keys)] = value;
    } else {
        let keys = [
            "id",
            "after",
            "after",
            "after",
            "steps",
            "copy",
            "backend",
            "branch",
            "agent_args",
            "setup",
            "repo",
        ];
        goal[*rng.pick(&keys)] = value;
    }
}

/// Run all programs in one jq, and compare the answers.
fn compare(cases: &[Case]) {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let script =
        std::fs::read_to_string(format!("{root}/pefleet.sh")).expect("pefleet.sh is there");
    let start = script.find("\nJQ_DEFS='\n").expect("JQ_DEFS begins") + "\nJQ_DEFS='".len();
    let defs = &script[start..start + script[start..].find('\'').expect("JQ_DEFS ends")];
    let filters = include_str!("filters.jq");
    check_copies(&script, filters);

    // Equal programs become one branch, so that jq has less to compile.
    let mut programs: Vec<&str> = cases
        .iter()
        .flat_map(|c| &c.asked)
        .map(|a| a.1.as_str())
        .collect();
    programs.sort_unstable();
    programs.dedup();
    let mut input = String::new();
    for case in cases {
        let numbers = case
            .asked
            .iter()
            .map(|a| programs.binary_search(&a.1.as_str()).unwrap());
        let c = &case.config;
        let line = json!({
            "queue": case.queue, "asked": numbers.collect::<Vec<_>>(), "ph": c.park_holds, "max": c.max_errands,
            "max_parallel": c.max_parallel, "secs": c.watch_secs, "now": NOW,
        });
        input += &format!("{line}\n");
    }
    let mut program =
        format!("{defs}\n{filters}\ndef answer($n; $ph; $max; $max_parallel; $secs; $now):\n");
    program += &branches(&programs, 0);
    program += ";\n. as $c | .asked[] as $n | $c.queue
        | try answer($n; $c.ph; $c.max; $c.max_parallel; $c.secs; $c.now) catch {error: true}";
    let dir = env!("CARGO_TARGET_TMPDIR");
    let (file, data) = (format!("{dir}/compare.jq"), format!("{dir}/queues.json"));
    std::fs::write(&file, program).unwrap();
    std::fs::File::create(&data)
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();

    let jq = Command::new("jq")
        .args(["-c", "-f", &file, &data])
        .stdin(Stdio::null())
        .output()
        .expect("this test needs jq");
    assert!(
        jq.status.success(),
        "jq failed: {}",
        String::from_utf8_lossy(&jq.stderr)
    );
    let output = String::from_utf8(jq.stdout).unwrap();
    let mut answers = output
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap());

    let (mut count, mut wrong) = (0, Vec::new());
    for (i, case) in cases.iter().enumerate() {
        for (name, program, kernel) in &case.asked {
            let bash = answers.next().expect("one answer for each question");
            count += 1;
            if !same(&bash, kernel) {
                wrong.push(format!(
                    "case {i} of seed {SEED}: {name}\nconfig: {:?}\nqueue: {}\nprogram: {program}\npefleet.sh: {bash}\nkernel:     {kernel}\n",
                    case.config, case.queue
                ));
            }
        }
    }
    assert!(answers.next().is_none());
    assert!(
        wrong.is_empty(),
        "{} of {count} answers differ. The first ones:\n\n{}",
        wrong.len(),
        wrong[..wrong.len().min(3)].join("\n")
    );
    assert!(count > 5000, "only {count} questions");
}

/// A choice between the programs that does not get deep
fn branches(programs: &[&str], first: usize) -> String {
    if let [program] = programs {
        return format!("({program})");
    }
    let half = programs.len() / 2;
    format!(
        "if $n < {} then {} else {} end",
        first + half,
        branches(&programs[..half], first),
        branches(&programs[half..], first + half)
    )
}

/// The copies in filters.jq have to be what pefleet.sh runs.
fn check_copies(script: &str, filters: &str) {
    let dense = |text: &str| text.split_whitespace().collect::<String>();
    let script = dense(script);
    let copies: Vec<&str> = filters.split("\ndef ").skip(1).collect();
    assert!(copies.len() > 25);
    for copy in copies {
        let (head, body) = copy.split_once(":\n").expect("a definition has a head");
        let body = body.split("\n;").next().unwrap();
        assert!(
            script.contains(&dense(body)),
            "pefleet.sh does not have this any more: {head}"
        );
    }
}
