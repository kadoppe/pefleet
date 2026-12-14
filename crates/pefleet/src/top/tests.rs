use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use std::{mem, ptr, thread};

use serde_json::{Value, json};

use super::all::{merged, turns};
use super::full::{self, AMBER, BG, BLUE, CYAN, EMBER, GREEN, INK, Look, PINK, RED, SPANS};
use super::object::Steps;
use super::{Beside, is_for_a_moment, parse, turn};
use crate::screen::{Color, Grid};

/// An object of a made-up project
const OBJECT: &str = include_str!("../../tests/texts/top.json");

const SIZE: (usize, usize) = (150, 44);

fn object() -> Value {
    serde_json::from_str(OBJECT).unwrap()
}

/// In UTC, so that the pictures are the same everywhere
fn utc(time: i64) -> String {
    let (days, secs) = (time.div_euclid(86400), time.rem_euclid(86400));
    // All of it is in the days before and after 2026-12-13.
    let day = 13 + days - 20800;
    let (hours, minutes) = (secs / 3600, secs / 60 % 60);
    format!("2026-12-{day:02} {hours:02}:{minutes:02}:{:02}", secs % 60)
}

static NO_TURNS: BTreeMap<String, usize> = BTreeMap::new();

fn look(object: &Value) -> Look<'static> {
    Look {
        size: SIZE,
        now: object["as_of"].as_i64().unwrap(),
        age: 0,
        clock: 0.0,
        still: true,
        span: full::FIRST_SPAN,
        tint: true,
        turns: &NO_TURNS,
        many: false,
        local: utc,
    }
}

fn draw(object: &Value) -> Grid {
    full::draw(object, &look(object))
}

/// Compare with a picture in `tests/texts`, and keep the new one where a person can look at it.
fn assert_picture(grid: &Grid, name: &str, expected: &str) {
    let text = grid.text();
    if text != expected {
        let path = std::env::temp_dir().join(format!("pefleet-{name}"));
        std::fs::write(&path, &text).unwrap();
        panic!(
            "{name} is different. It is now:\n{text}\nalso in {}",
            path.display()
        );
    }
}

/// Where a text stands
fn find(grid: &Grid, text: &str) -> (usize, usize) {
    let found = grid.text().lines().enumerate().find_map(|(y, line)| {
        let at = line.find(text)?;
        Some((line[..at].chars().count(), y))
    });
    found.unwrap_or_else(|| panic!("no {text:?} in\n{}", grid.text()))
}

fn ink(grid: &Grid, text: &str) -> Color {
    let (x, y) = find(grid, text);
    grid.cell(x, y).unwrap().fg
}

fn behind(grid: &Grid, text: &str) -> Color {
    let (x, y) = find(grid, text);
    grid.cell(x, y).unwrap().bg
}

#[test]
fn the_view_shows_the_object() {
    let object = object();
    let trace = include_str!("../../tests/texts/top-trace.txt");
    assert_picture(&draw(&object), "top-trace.txt", trace);
    let flow = include_str!("../../tests/texts/top-flow.txt");
    let look = Look {
        span: 2,
        ..look(&object)
    };
    assert_picture(&full::draw(&object, &look), "top-flow.txt", flow);
}

#[test]
fn a_color_means_the_same_everywhere() {
    let object = object();
    let wide = Look {
        size: (190, 44),
        ..look(&object)
    };
    let grid = full::draw(&object, &wide);
    for (text, color) in [
        ("design 0", BLUE),
        ("impl 3", CYAN),
        ("suite 2", AMBER),
        ("review 1", PINK),
        ("land 2", GREEN),
        ("◆ pager", PINK),
        ("✖ upload", RED),
        ("×××", RED),
        ("suite ◂ 2", AMBER),
        ("quiet 4m", AMBER),
    ] {
        assert_eq!(ink(&grid, text), color, "{text}");
    }
    for (text, color) in [
        (" BOTTLENECK suite 3 ", AMBER),
        (" NEEDS YOU 2 ", PINK),
        (" holds up 1 ", AMBER),
        (" starts land ", CYAN),
    ] {
        assert_eq!(behind(&grid, text), color, "{text}");
    }
}

/// The columns where a goal got done, below the graph
fn marks(grid: &Grid) -> Vec<usize> {
    let mark = |x: &usize| grid.cell(*x, 5).is_some_and(|cell| cell.ch == '▴');
    let marks: Vec<usize> = (0..SIZE.0).filter(mark).collect();
    assert!(marks.iter().all(|x| grid.cell(*x, 5).unwrap().fg == EMBER));
    marks
}

#[test]
fn a_goal_that_got_done_is_one_mark_at_its_time() {
    let mut object = object();
    let now = object["as_of"].as_i64().unwrap();
    // 900 seconds ago. The same goal is in three places of the object.
    let grid = draw(&object);
    assert_eq!(marks(&grid), [SIZE.0 - 2 - 90]);
    let graph = |grid: &Grid| -> Vec<_> {
        let all = (1..5).flat_map(|y| (0..SIZE.0).map(move |x| (x, y)));
        all.map(|(x, y)| *grid.cell(x, y).unwrap()).collect()
    };
    object["done"] = json!([]);
    object["wire"] = json!([]);
    assert_eq!(marks(&draw(&object)), marks(&grid));
    object["goals"][0]["done_at"] = json!(1);
    let without = draw(&object);
    assert!(marks(&without).is_empty());
    // The graph only shows how much the workers did.
    assert_eq!(graph(&without), graph(&grid));
    assert!(graph(&grid).iter().any(|cell| cell.ch == '█'));
    find(&without, "now");
    // Also if it got done just after the object was begun
    for at in [now, now + 20] {
        object["wire"] = json!([{"at": at, "goal": "login", "event": "done"}]);
        assert_eq!(marks(&draw(&object)), [SIZE.0 - 2]);
    }
}

#[test]
fn a_single_record_is_seen_next_to_many() {
    let mut object = object();
    let mut counts = vec![0; 720];
    counts[600] = 500;
    counts[719] = 1;
    object["pulse"]["counts"] = json!(counts);
    let grid = draw(&object);
    assert_eq!(grid.cell(SIZE.0 - 2, 4).unwrap().ch, '▁');
    find(&grid, " 500 ");
    // Of another length, the values do not fit into the columns.
    object["pulse"]["every"] = json!(300);
    assert!(!draw(&object).text().contains("a minute"));
}

#[test]
fn the_graph_says_how_far_back_it_goes() {
    let mut object = object();
    let now = object["as_of"].as_i64().unwrap();
    let (start, y) = find(&draw(&object), "20m ago");
    assert_eq!((start, y), (25, 5));
    // A mark at the same place moves the words, and they are right there too.
    object["done"] = json!([{"goal": "a", "at": now - 1180}]);
    let grid = draw(&object);
    assert_eq!(marks(&grid)[0], 30);
    assert_eq!(find(&grid, "19m ago"), (32, 5));
}

#[test]
fn the_mark_is_there_where_it_has_room() {
    let mut object = object();
    let grid = draw(&object);
    let lowest = |x: usize| {
        let cell = grid.cell(x, 4).unwrap();
        (cell.ch, cell.fg)
    };
    assert_eq!([3, 7, 11].map(lowest), [INK, EMBER, INK].map(|c| ('█', c)));
    assert_eq!([6, 10, 14, 15].map(|x| lowest(x).0), [' '; 4]);

    // With many workers on few lines, the graph has three of them, and all columns.
    let worker = object["goals"][1].clone();
    object["goals"] = (0..20).map(|_| worker.clone()).collect();
    let low = Look {
        size: (150, 38),
        ..look(&object)
    };
    let grid = full::draw(&object, &low);
    assert_eq!(find(&grid, " LINE ").1, 4);
    assert_eq!(find(&grid, " 0 ·"), (7, 2));
    assert_eq!(find(&grid, "rec/min"), (2, 3));
}

#[test]
fn only_decoration_moves_by_itself() {
    let object = object();
    let at = |clock: f64, still: bool| {
        let look = Look {
            clock,
            still,
            ..look(&object)
        };
        full::draw(&object, &look)
    };
    let cells = |grid: &Grid| -> Vec<_> {
        let all = (0..SIZE.1).flat_map(|y| (0..SIZE.0).map(move |x| (x, y)));
        all.map(|(x, y)| *grid.cell(x, y).unwrap()).collect()
    };
    assert_eq!(cells(&at(0.0, true)), cells(&at(1.7, true)));
    assert_ne!(cells(&at(0.0, false)), cells(&at(1.7, false)));
    // The graph at the top changes only with the data.
    let top = 6 * SIZE.0;
    assert_eq!(cells(&at(0.0, false))[..top], cells(&at(1.7, false))[..top]);
    // No word changes: without the arrows and the block at the end of WIRE, the texts are the same.
    let words = |grid: &Grid| -> Vec<String> {
        let text = grid.text().replace(['▸', '█'], "╌").replace('╌', " ");
        // Nor is the last line of interest, which names what the key `m` does.
        let lines = text.lines().skip(6).take(SIZE.1 - 7);
        lines.map(|line| line.trim_end().to_string()).collect()
    };
    assert_eq!(words(&at(0.0, true)), words(&at(1.7, false)));
}

#[test]
fn what_is_missing_is_said() {
    let mut broken = object();
    broken["daemon"] = Value::Null;
    let grid = draw(&broken);
    assert_eq!(ink(&grid, "○ NO DAEMON"), RED);
    find(&grid, "11 goals are open. Start it with: pefleet run");
    find(&grid, "NEEDS YOU 3");

    let mut broken = object();
    broken["queue"]["problem"] = json!("the file ends in the middle");
    broken["goals"] = json!([]);
    let grid = draw(&broken);
    find(&grid, "✖ the queue cannot be read");
    find(&grid, "the file ends in the middle");

    let empty = json!({"as_of": 1797172200, "daemon": {"since": 1797172100}, "goals": []});
    let grid = draw(&empty);
    find(&grid, "no goals. Add one: pefleet add ID");
    find(&grid, "NOTHING NEEDS YOU");
    find(&grid, "the queue is empty");

    let object = object();
    let old = Look {
        age: 7300,
        ..look(&object)
    };
    assert_eq!(ink(&full::draw(&object, &old), "as it was 2h01 ago"), AMBER);
}

#[test]
fn a_worker_at_a_dialog_is_to_be_answered_in_its_terminal() {
    let mut object = object();
    let need = json!({"why": "dialog", "since": 1797172100, "gate": null, "commit": null,
        "text": "the agent is waiting for an approval or an answer"});
    // One that is at work, and one at a gate with an errand
    object["goals"][2]["needs_person"] = need.clone();
    object["goals"][4]["needs_person"] = need;
    object["goals"][4]["busy_with"] = json!("errand");
    let grid = draw(&object);
    for name in ["checkout", "pager"] {
        assert_eq!(ink(&grid, &format!("? {name} 1m")), AMBER);
    }
    let picture = grid.text();
    let what = "answer in the worker's terminal, it asks something";
    assert_eq!(picture.matches(what).count(), 2, "{picture}");
    let marks = picture.lines().find(|line| line.contains("● ○")).unwrap();
    assert_eq!(marks.matches('?').count(), 2, "{marks}");
    assert!(!marks.contains('◆'), "{marks}");

    // The same at the top, also for a goal that is done and has an errand
    find(&grid, "you 3 ");
    object["goals"][0]["needs_person"] = object["goals"][2]["needs_person"].clone();
    find(&draw(&object), "you 4 ");
}

#[test]
fn a_person_who_stops_everything_is_no_bottleneck() {
    let mut object = object();
    object["bottleneck"]["kind"] = json!("person");
    assert!(!draw(&object).text().contains("BOTTLENECK"));
    object["bottleneck"]["kind"] = json!("slot");
    let grid = draw(&object);
    assert!(!grid.text().contains("BOTTLENECK"));
    assert_eq!(ink(&grid, "▮▮▮▯ 3/4  3 wait"), AMBER);
}

#[test]
fn it_fits_into_every_size() {
    let mut object = object();
    // Many of everything
    let goals = object["goals"].as_array().unwrap().clone();
    let mut many = Vec::new();
    for n in 0..8 {
        for goal in &goals {
            let mut goal = goal.clone();
            goal["goal"] = json!(format!("{}-{n}", goal["goal"].as_str().unwrap()));
            many.push(goal);
        }
    }
    let crowded = {
        let mut crowded = object.clone();
        crowded["goals"] = json!(many);
        crowded
    };
    for size in [
        (110, 38),
        (111, 39),
        (120, 40),
        (150, 44),
        (190, 54),
        (400, 120),
    ] {
        for span in 0..SPANS.len() {
            for object in [&object, &crowded] {
                let look = Look {
                    size,
                    span,
                    ..look(object)
                };
                let text = full::draw(object, &look).text();
                // Each edge has to be whole, so nothing has been written over it.
                for corner in ['┏', '┓', '┗', '┛'] {
                    assert_eq!(text.matches(corner).count(), 6, "{size:?}\n{text}");
                }
                for title in ["LINE", "WORKERS", "NEEDS YOU", "QUEUE", "WIRE"] {
                    assert!(text.contains(title), "{title} {size:?}\n{text}");
                }
            }
        }
    }
    let least = Look {
        size: (110, 38),
        ..look(&crowded)
    };
    let text = full::draw(&crowded, &least).text();
    assert!(text.contains("more at work"), "{text}");
    for size in [(109, 60), (200, 37), (1, 1), (0, 0)] {
        let look = Look {
            size,
            ..look(&object)
        };
        let text = full::draw(&object, &look).text();
        assert!(!text.contains("LINE"), "{size:?}");
    }
    object["as_of"] = json!(0);
    draw(&object);
}

#[test]
fn an_object_with_other_contents_is_no_problem() {
    let mut strange = object();
    for goal in strange["goals"].as_array_mut().unwrap() {
        goal["steps"] = json!([]);
        goal["activity"] = json!([-5, "x", 1e300]);
        goal["since"] = json!(i64::from(i32::MAX) * 1000);
    }
    strange["trace"][0]["from"] = Value::Null;
    strange["trace"][1]["to"] = json!(0);
    strange["pulse"] = json!({"every": 0, "counts": [1, null]});
    strange["slots"] = json!({"limit": -1, "taken": 1000});
    draw(&strange);
    draw(&json!({"as_of": 1797172200}));
    // Goals that wait for each other
    let waits = |goal: &str, other: &str| json!({"goal": goal, "status": "pending", "waits_for": [{"kind": "after", "goals": [other]}]});
    let circle = json!({"as_of": 1797172200, "goals": [waits("a", "b"), waits("b", "a")]});
    find(&draw(&circle), "└─a");
}

#[test]
fn what_nobody_knows_is_dotted() {
    let mut object = object();
    let now = object["as_of"].as_i64().unwrap();
    // `login` has a hole between its gate and its last step, in the middle of the span.
    let grid = draw(&object);
    let text = grid.text();
    let row = text.lines().find(|line| line.contains("│ login")).unwrap();
    assert!(row.contains("▒┈┈") && row.contains("┈━"), "{row}");
    object["history_since"] = json!(now - 5400);
    object["trace"] = json!([]);
    let mut line = object["wire"][0].clone();
    line["state"] = json!("working");
    line["from"] = json!(now - 3600);
    object["trace"] = json!([line]);
    let text = draw(&object).text();
    let row = text.lines().find(|line| line.contains("│ tags")).unwrap();
    assert!(row.contains("┈┈┈┈┈") && row.contains("━━━━"), "{row}");
}

#[test]
fn steps_that_do_not_fit_come_together() {
    let steps = |names: &[&str]| -> Value {
        let step =
            |name: &&str| json!({"name": name, "gate": name.starts_with("ok"), "resources": []});
        names.iter().map(step).collect()
    };
    let goal = |names: &[&str], at: &str| json!({"goal": at, "status": "running", "step": at, "steps": steps(names)});
    let mut object = json!({"as_of": 1797172200, "goals": [
        goal(&["a", "ok-a", "c", "ok-c", "e"], "c"),
        goal(&["a", "b", "ok-c", "e"], "b"),
    ]});
    // `b` comes before `ok-c`, the next one that the longer list has.
    assert_eq!(
        Steps::of(&object).names,
        ["a", "ok-a", "c", "b", "ok-c", "e"]
    );
    let line = |object: &Value, width: usize| {
        let look = Look {
            size: (width, 38),
            ..look(object)
        };
        full::draw(object, &look)
            .text()
            .lines()
            .nth(7)
            .unwrap()
            .to_string()
    };
    let words = |line: String| -> Vec<String> {
        let words = line.split_whitespace().filter(|word| *word != "│");
        let words = words.filter(|word| word.parse::<usize>().is_err());
        words.map(str::to_string).collect()
    };
    let all = ["a", "ok-a", "c", "b", "ok-c", "e", "done"];
    assert_eq!(words(line(&object, 150)), all);
    assert_eq!(
        words(line(&object, 110)),
        ["a", "gates", "c", "b", "e", "done"]
    );
    object["goals"].as_array_mut().unwrap().extend([
        goal(&["f", "g", "h"], "f"),
        goal(&["f", "g", "h"], "g"),
        goal(&["f", "g", "h"], "h"),
    ]);
    assert_eq!(words(line(&object, 110)), ["c", "b", "f", "g", "h", "done"]);
    let extra = goal(&["k"], "k");
    object["goals"].as_array_mut().unwrap().push(extra);
    let row = line(&object, 110);
    assert!(row.contains("+2 2"), "{row}");
}

#[test]
fn a_spinner_turns_only_when_its_worker_writes() {
    let before = object();
    let mut after = before.clone();
    after["goals"][1]["record_at"] = json!(1797172201);
    let mut turns = BTreeMap::new();
    turn(&mut turns, &before, &after);
    assert_eq!(turns, BTreeMap::from([("search".to_string(), 1)]));
    turn(&mut turns, &after, &after);
    assert_eq!(turns["search"], 1);
}

#[test]
fn half_an_object_is_none() {
    assert!(parse(&OBJECT.as_bytes()[..OBJECT.len() / 2], true).is_err());
    assert!(parse(b"", true).is_err());
    assert!(parse(b"[1]", true).is_err());
    assert!(parse(b"{\"a\": 1}", true).is_err());
    let two = parse(b"{\"as_of\": 1}\n{\"as_of\": 2}\n", true).unwrap();
    assert_eq!(two, [json!({"as_of": 1}), json!({"as_of": 2})]);
    assert!(parse(b"{\"as_of\": 1}\n{\"as_of\": ", true).is_err());
}

#[test]
fn without_a_tint_all_panels_are_black() {
    let object = object();
    let look = Look {
        tint: false,
        ..look(&object)
    };
    let grid = full::draw(&object, &look);
    assert_eq!(behind(&grid, "who waits for what"), BG);
    assert_ne!(behind(&draw(&object), "who waits for what"), BG);
}

#[test]
fn the_last_column_of_trace_is_how_it_is_now() {
    let mut object = object();
    let now = object["as_of"].as_i64().unwrap();
    for line in object["trace"].as_array_mut().unwrap() {
        if line["goal"] == "pager" && line["to"].is_null() {
            line["from"] = json!(now - 5);
        }
        if line["goal"] == "pager" && line["step"] == "suite" {
            line["to"] = json!(now - 5);
        }
    }
    let text = draw(&object).text();
    let row = text.lines().find(|line| line.contains("│ pager")).unwrap();
    assert!(row.contains("━▒  │"), "{row}");
}

#[test]
fn little_data_gives_no_wrong_words() {
    let now = 1797172200;
    let quiet = json!({"as_of": now, "history_since": now - 90000, "goals": [
        {"goal": "a", "status": "gate", "busy_with": "errand", "step": "ok", "steps": []},
    ]});
    let grid = draw(&quiet);
    find(&grid, " 0 records in the last minute");
    find(&grid, "no goal was under way");
    // On an errand, the worker is at work although its goal is at a gate.
    assert!(!grid.text().contains("nobody is at work"));
    let unknown = json!({"as_of": now, "goals": []});
    find(&draw(&unknown), "nothing is known yet");
}

#[test]
fn a_long_chain_stays_in_its_column() {
    let goal = |n: usize| {
        json!({"goal": format!("goal-{n}"), "status": "pending", "waits_for": [
            {"kind": "after", "goals": [format!("goal-{}", n - 1)]},
        ]})
    };
    let mut goals = vec![json!({"goal": "goal-0", "status": "running", "steps": []})];
    goals.extend((1..30).map(goal));
    let text = draw(&json!({"as_of": 1797172200, "goals": goals})).text();
    assert!(text.contains("└─goal-14"), "{text}");
    assert_eq!(text.matches('┛').count(), 6, "{text}");
}

#[test]
fn a_thread_looks_again_and_again_and_gets_no_signal() {
    // SAFETY: the pointers are valid for the time of the calls. Without a new set, nothing changes.
    let blocked = || unsafe {
        let mut set: libc::sigset_t = mem::zeroed();
        libc::pthread_sigmask(libc::SIG_BLOCK, ptr::null(), &mut set);
        let all = [libc::SIGHUP, libc::SIGINT, libc::SIGTERM, libc::SIGQUIT];
        all.map(|signal| libc::sigismember(&set, signal) == 1)
    };
    let mut looks = 0;
    let look = move |span| {
        looks += 1;
        assert!(span < 100, "no such span");
        json!({"span": span, "looks": looks, "blocked": blocked()})
    };
    let mut beside = Beside::start(Box::new(look), 10);
    let wait = |beside: &Beside, fits: &dyn Fn(&Value) -> bool| -> Value {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            assert!(Instant::now() < end, "no such object comes");
            let next = beside.latest.lock().unwrap().take();
            if let Some(next) = next.filter(fits) {
                return next;
            }
            thread::sleep(Duration::from_millis(5));
        }
    };
    let third = wait(&beside, &|object| object["looks"].as_i64() >= Some(3));
    assert_eq!(third["blocked"], json!([true, true, true, true]));
    assert_eq!(blocked(), [false; 4], "this thread still gets them");
    beside.spans.send(20).unwrap();
    wait(&beside, &|object| object["span"] == 20);
    assert_eq!(beside.end(), None);

    // Nobody has to wait for it to know that it is broken.
    beside.spans.send(100).unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    let why = loop {
        assert!(Instant::now() < end, "it goes on");
        if let Some(why) = beside.end() {
            break why;
        }
        thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(why, "no such span");
}

#[test]
fn a_queue_that_cannot_be_read_for_a_moment_stays_on_the_screen() {
    let at =
        |time: i64, problem: Option<&str>| json!({"as_of": time, "queue": {"problem": problem}});
    let shown = at(100, None);
    assert!(is_for_a_moment(&shown, &at(102, Some("half"))));
    assert!(!is_for_a_moment(&shown, &at(103, Some("half"))));
    assert!(!is_for_a_moment(&shown, &at(101, None)));
    // It was wrong before.
    assert!(!is_for_a_moment(
        &at(100, Some("half")),
        &at(101, Some("other"))
    ));
}

/// The object as that of a queue of this name
fn named(name: &str, home: &str) -> Value {
    let mut object = object();
    object["queue"] = json!({"name": name, "home": home, "call": format!("cd {home} && pefleet"), "problem": null});
    object
}

#[test]
fn several_queues_are_in_one_view() {
    let shop = named("shop", "/a/shop/.pefleet");
    let mut web = named("web", "/a/web/.pefleet");
    web["quiet_from"] = json!(1000);
    let more = web["goals"][5].clone();
    web["goals"].as_array_mut().unwrap().push(more);
    web["bottleneck"]["goals"] = json!(["tags", "export", "theme", "print"]);
    let mut infra = named("infra", "/a/infra/.pefleet");
    infra["daemon"] = Value::Null;
    infra["bottleneck"] =
        json!({"kind": "person", "name": "a", "goals": ["a", "b", "c", "d", "e"]});
    for key in ["trace", "wire", "done"] {
        infra[key] = json!([]);
    }
    infra["goals"] = json!([{"goal": "dns", "status": "pending", "steps": [], "waits_for": []}]);
    let mut lost = named("lost", "/a/lost/.pefleet");
    lost["queue"]["problem"] = json!("the file ends in the middle");
    lost["goals"] = json!([]);

    let all = merged(&[&shop, &web, &infra, &lost], 0);
    let wide = Look {
        size: (230, 60),
        ..look(&all)
    };
    let grid = full::draw(&all, &wide);
    assert_eq!(ink(&grid, "3/4  web 3/4  infra NO DAEMON"), CYAN);
    assert_eq!(ink(&grid, "NO DAEMON"), RED);
    assert_eq!(ink(&grid, "UNREADABLE"), RED);
    // The largest one, and not that of a person
    assert_eq!(behind(&grid, " BOTTLENECK web/suite 4 "), AMBER);
    // Steps of the same name share a column, and with them their goals.
    find(&grid, "land 4");
    // The goals keep their queues wherever they are.
    for text in [
        "✖ infra",
        "no daemon runs, 1 goal is open: cd /a/infra/.pefleet && pefleet run",
        "the queue cannot be read: the file ends in the middle",
        "◆ web/pager",
        "suite ◂ 2  shop/search has it",
        "└─web/docs",
        "& shop/tags",
        "│ web/upload ",
        "14:29:56 web/search ",
    ] {
        find(&grid, text);
    }
    // Each queue has its own limit for this.
    assert_eq!(grid.text().matches("quiet 4m").count(), 1);
    let seen = BTreeMap::from([("search".to_string(), 3)]);
    let turns = turns([(&shop, &NO_TURNS), (&web, &seen)].into_iter());
    assert_eq!(turns, BTreeMap::from([("web/search".to_string(), 3)]));
}

#[test]
fn queues_of_the_same_name_are_told_apart() {
    let queues = [
        named("app", "/work/one/app/.pefleet"),
        named("app", "/work/two/app/.pefleet"),
        named("web", "/work/web/.pefleet"),
    ];
    let names = |objects: &[&Value]| -> Vec<String> {
        let all = merged(objects, 0);
        let queues = all["queues"].as_array().unwrap().iter();
        queues
            .map(|queue| queue["queue"]["name"].as_str().unwrap().into())
            .collect()
    };
    let [one, two, web] = &queues;
    assert_eq!(names(&[one, two, web]), ["one/app", "two/app", "web"]);
    assert_eq!(names(&[one, web]), ["app", "web"]);
    // Room for the goal is left, unless two would look the same.
    let long = named("customer-dashboard", "/work/cd/.pefleet");
    assert_eq!(names(&[&long, web]), ["customer-…", "web"]);
    let other = named("customer-data", "/work/data/.pefleet");
    let whole = ["customer-dashboard", "customer-data"];
    assert_eq!(names(&[&long, &other]), whole);
    // A home beside the one that is in a directory of its name
    let beside = named("app", "/work/one/app");
    let all = names(&[one, &beside]);
    assert_ne!(all[0], all[1]);
}

#[test]
fn records_of_the_same_time_are_added() {
    let with = |as_of: i64, counts: Value| json!({"as_of": as_of, "goals": [], "pulse": {"every": 5, "counts": counts}});
    let newest = with(1005, json!([1, 2, 3]));
    let same = with(1009, json!([10, 20, 30]));
    let before = with(1004, json!([100, 200, 300]));
    let old = with(5, json!([7, 7, 7]));
    let all = merged(&[&newest, &same, &before, &old], 0);
    assert_eq!(all["as_of"], 1009);
    assert_eq!(all["pulse"]["counts"], json!([211.0, 322.0, 33.0]));
}

#[test]
fn an_old_object_among_new_ones_says_so() {
    let shop = named("shop", "/a/shop/.pefleet");
    let mut web = named("web", "/a/web/.pefleet");
    web["as_of"] = json!(shop["as_of"].as_i64().unwrap() - 120);
    let grid = draw(&merged(&[&shop, &web], 0));
    assert_eq!(ink(&grid, "2m ago"), AMBER);
    find(&grid, "web 3/4 2m ago");
    assert!(!grid.text().contains("as it was"));
    // Many queues do not push the time away.
    let many: Vec<Value> = (0..30)
        .map(|n| named(&format!("queue-{n}"), &format!("/{n}/.pefleet")))
        .collect();
    let grid = draw(&merged(&many.iter().collect::<Vec<_>>(), 0));
    find(&grid, "queue-0 3/4");
    find(&grid, "+2");
    find(&grid, "14:30:00");
    let all = merged(&many.iter().collect::<Vec<_>>(), 0);
    // At each width, or the names would end before the words by chance.
    for width in 150..190 {
        let old = Look {
            age: 3000,
            size: (width, 50),
            ..look(&all)
        };
        let text = full::draw(&all, &old).text();
        let first = text.lines().next().unwrap();
        assert!(first.contains(" as it was 50m ago  14:30:00"), "{first}");
    }
    // And none at all is said too.
    find(&draw(&merged(&[], 1797172200)), "no queue has a daemon");
}
