use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use std::{mem, ptr, thread};

use serde_json::{Value, json};

use super::all::{merged, turns, whole_names};
use super::choice::{Choice, Part, Person, Picture};
use super::full::{
    self, AMBER, BG, BLUE, CYAN, DIM, EMBER, GRAY, GREEN, INK, LINE, Look, MID, PINK, RED, SPANS,
};
use super::object::Steps;
use super::signs::Signs;
use super::{Beside, Page, is_for_a_moment, parse, turn};
use crate::screen::{self, Color, Depth, Grid, Key, mix};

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
        sandbox: false,
        size: SIZE,
        now: object["as_of"].as_i64().unwrap(),
        age: 0,
        clock: 0.0,
        still: true,
        span: full::FIRST_SPAN,
        tint: true,
        shades: true,
        turns: &NO_TURNS,
        many: false,
        local: utc,
        chosen: None,
        colors: true,
        signs: Signs::default(),
    }
}

fn draw(object: &Value) -> Grid {
    picture(object, &look(object))
}

/// The view as a person sees it at first
fn picture(object: &Value, look: &Look) -> Grid {
    super::draw(object, look, &[]).grid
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
    assert_picture(&picture(&object, &look), "top-flow.txt", flow);
}

#[test]
fn a_color_means_the_same_everywhere() {
    let object = object();
    let wide = Look {
        size: (190, 44),
        ..look(&object)
    };
    let grid = picture(&object, &wide);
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

/// With the constants themselves: some are close to a limit between two colors of a terminal.
#[test]
fn each_color_has_one_in_the_scheme_of_a_terminal() {
    for (color, code) in [
        (BG, ""),
        (INK, ""),
        (MID, ";2"),
        (DIM, ";2"),
        (LINE, ";2"),
        (GREEN, ";32"),
        (CYAN, ";36"),
        (PINK, ";35"),
        (BLUE, ";34"),
        (AMBER, ";33"),
        (EMBER, ";33"),
        (RED, ";31"),
        (GRAY, ""),
        // A worker that is quiet
        (mix(GREEN, BG, 0.5), ";2;32"),
        (mix(BLUE, BG, 0.5), ";2;34"),
    ] {
        let mut grid = Grid::new(1, 1, BG);
        grid.put(0, 0, "x", color);
        let all = screen::changes(None, &grid, Depth::Scheme);
        assert!(
            all.ends_with(&format!("\x1b[0{code}mx")),
            "{color:?}: {all:?}"
        );
    }
}

#[test]
fn without_shades_nothing_is_between_two_colors() {
    let object = object();
    let shades = draw(&object);
    let look = Look {
        shades: false,
        ..look(&object)
    };
    let plain = picture(&object, &look);
    let (x, y) = find(&plain, "┤ TRACE");
    let edge = |grid: &Grid| grid.cell(x - 2, y + 1).map(|cell| (cell.ch, cell.fg));
    assert_eq!(edge(&plain), Some(('│', LINE)));
    assert_ne!(edge(&shades), Some(('│', LINE)));
    // The current step of a worker is brighter, or has the color that it has everywhere.
    let has = |grid: &Grid, color: Color| {
        let mut cells = (0..SIZE.0).flat_map(|x| (0..SIZE.1).map(move |y| (x, y)));
        cells.any(|(x, y)| {
            let cell = grid.cell(x, y).unwrap();
            cell.ch == '■' && cell.fg == color
        })
    };
    let bright = mix(CYAN, INK, 0.55);
    assert_eq!((has(&shades, bright), has(&plain, bright)), (true, false));
    assert!(has(&plain, CYAN));
}

#[test]
fn without_shades_what_is_new_or_moves_keeps_its_color() {
    let mut object = object();
    let now = object["as_of"].clone();
    for goal in object["goals"].as_array_mut().unwrap() {
        goal["record_at"] = now.clone();
    }
    let look = Look {
        shades: false,
        still: false,
        ..look(&object)
    };
    let grid = picture(&object, &look);
    let (_, line) = find(&grid, "┤ LINE");
    let (mut marks, mut arrows, mut dots) = (0, 0, 0);
    for (x, y) in (line + 1..SIZE.1).flat_map(|y| (0..SIZE.0).map(move |x| (x, y))) {
        let cell = grid.cell(x, y).unwrap();
        match cell.ch {
            '●' => marks += 1,
            '▸' => arrows += 1,
            '\u{2801}'..='\u{28ff}' => dots += 1,
            _ => continue,
        }
        let mut one = Grid::new(1, 1, BG);
        one.put(0, 0, "x", cell.fg);
        let sent = screen::changes(None, &one, Depth::Scheme);
        assert!(sent.contains(";3"), "{} at {x}, {y}: {sent:?}", cell.ch);
    }
    assert!(marks > 0 && arrows > 0 && dots > 0, "{}", grid.text());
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
    let grid = picture(&object, &low);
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
        picture(&object, &look)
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
    broken["slots"]["taken"] = Value::Null;
    broken["goals"] = json!([]);
    let grid = draw(&broken);
    find(&grid, "✖ the queue cannot be read");
    find(&grid, "the file ends in the middle");

    // This one can be read, and its goals are there.
    let mut damaged = object();
    damaged["queue"]["problem"] = json!("duplicate ID: a");
    let grid = draw(&damaged);
    find(&grid, "✖ the queue is damaged");
    find(&grid, "duplicate ID: a");
    find(&grid, "search");
    assert_eq!(ink(&small(&damaged), "QUEUE DAMAGED"), RED);

    let mut full = object();
    full["disk"] = json!({"text": "no new goal starts until 6 GB are free"});
    let grid = draw(&full);
    find(&grid, "✖ little disk space");
    find(&grid, "no new goal starts until 6 GB are free");

    let mut limited = object();
    limited["usage_limit"] = json!({"text": "the agent has reached its usage limit"});
    let grid = draw(&limited);
    find(&grid, "✖ usage limit");
    find(&grid, "the agent has reached its usage limit");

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
    assert_eq!(ink(&picture(&object, &old), "as it was 2h01 ago"), AMBER);
}

#[test]
fn a_queue_without_open_goals_says_so_inside_of_its_panels() {
    let mut done = object();
    let goals = done["goals"].as_array_mut().unwrap();
    goals.retain(|goal| goal["status"] == "done");
    assert!(!goals.is_empty());
    let narrow = |object: &Value| {
        let size = (110, 38);
        picture(
            object,
            &Look {
                size,
                ..look(object)
            },
        )
    };
    let grid = narrow(&done);
    find(&grid, "all goals are done");
    assert!(!grid.text().contains("no goals"), "{}", grid.text());
    let (x, y) = find(&grid, "nothing open. Add a goal:");
    assert_eq!(find(&grid, "pefleet add ID \"what to do\""), (x, y + 1));

    // However long the command is, the edge stays.
    done["queue"]["call"] = json!("/somewhere/far/away/in/a/long/directory/bin/pefleet");
    let grid = narrow(&done);
    let (_, y) = find(&grid, "nothing open. Add a goal:");
    for line in [y, y + 1] {
        assert_eq!(grid.cell(109, line).unwrap().ch, '│', "{}", grid.text());
    }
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
                let text = picture(object, &look).text();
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
    let text = picture(&crowded, &least).text();
    assert!(text.contains("more at work"), "{text}");
    for size in [(109, 60), (200, 37), (1, 1), (0, 0)] {
        let look = Look {
            size,
            ..look(&object)
        };
        let text = picture(&object, &look).text();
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
        picture(object, &look)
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
    let grid = picture(&object, &look);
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
    lost["slots"]["taken"] = Value::Null;
    lost["goals"] = json!([]);

    let all = merged(&[&shop, &web, &infra, &lost], 0);
    let wide = Look {
        size: (230, 60),
        ..look(&all)
    };
    let grid = picture(&all, &wide);
    assert_eq!(ink(&grid, "3/4  web 3/4  infra NO DAEMON"), CYAN);
    assert_eq!(ink(&grid, "NO DAEMON"), RED);
    assert_eq!(ink(&grid, "UNREADABLE"), RED);
    let mut damaged = web.clone();
    damaged["queue"]["problem"] = json!("duplicate ID: a");
    assert_eq!(super::heads::how(&damaged), ("DAMAGED".into(), RED));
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
fn several_queues_are_in_the_small_view_too() {
    let mut web = jam();
    web["queue"] = json!({"name": "web", "home": "/a/web/.pefleet", "call": "pefleet"});
    web["quiet_from"] = json!(1000);
    let mut infra = named("infra", "/a/infra/.pefleet");
    infra["daemon"] = Value::Null;
    infra["goals"] = json!([{"goal": "dns", "status": "pending", "steps": [], "waits_for": []}]);
    let all = merged(&[&web, &infra], 0);
    let many = Look {
        many: true,
        ..sized(&all, (120, 24))
    };
    let grid = picture(&all, &many);
    assert_eq!(ink(&grid, "NO DAEMON"), RED);
    find(&grid, " pefleet   web 6/6   infra NO DAEMON");
    find(&grid, "infra: no daemon runs, 1 goal is open: cd /a/infra");
    find(&grid, "tab queue");
    // The limit of its queue
    assert!(!grid.text().contains("quiet"), "{}", grid.text());
    let help = super::draw(&all, &many, &[Page::Help]).grid;
    find(&help, "the next queue alone, or all again");
    let one = sized(&web, (120, 24));
    assert!(!picture(&web, &one).text().contains("tab queue"));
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
    // Two in one project, also if that is called like the directory of the queue
    let usual = named("pefleet", "/work/pefleet/.pefleet");
    let local = named("pefleet", "/work/pefleet/.local/pefleet");
    assert_eq!(
        whole_names(&[&local, &usual]),
        ["pefleet/.local", "pefleet"]
    );
    let copy = named("pefleet", "/copies/pefleet/.local/pefleet");
    assert_eq!(
        whole_names(&[&local, &copy]),
        ["work/pefleet", "copies/pefleet"]
    );
    // One that is kept outside of its project
    let kept = named("app", "/notes/x");
    assert_eq!(whole_names(&[one, &kept]), ["one/app", "app"]);
    let other = named("app", "/notes/y");
    assert_eq!(whole_names(&[&kept, &other]), ["app/x", "app/y"]);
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
        let text = picture(&all, &old).text();
        let first = text.lines().next().unwrap();
        assert!(first.contains(" as it was 50m ago  14:30:00"), "{first}");
    }
    // And none at all is said too.
    find(&draw(&merged(&[], 1797172200)), "no queue has a daemon");
}

/// Another object of the same project, at 22:48: one parked goal stops nearly everything.
fn jam() -> Value {
    serde_json::from_str(include_str!("../../tests/texts/top-small.json")).unwrap()
}

fn sized(object: &Value, size: (usize, usize)) -> Look<'static> {
    Look {
        size,
        ..look(object)
    }
}

fn goals_of(object: &mut Value) -> &mut Vec<Value> {
    object["goals"].as_array_mut().unwrap()
}

fn small(object: &Value) -> Grid {
    picture(object, &sized(object, (80, 24)))
}

fn line_with(grid: &Grid, what: &str) -> String {
    let text = grid.text();
    let line = text.lines().find(|line| line.contains(what));
    line.unwrap_or_else(|| panic!("no {what:?} in\n{text}"))
        .into()
}

#[test]
fn the_small_view_has_words() {
    let jam = jam();
    let narrow = include_str!("../../tests/texts/top-80x24.txt");
    assert_picture(&small(&jam), "top-80x24.txt", narrow);
    let wide = include_str!("../../tests/texts/top-120x24.txt");
    let grid = picture(&jam, &sized(&jam, (120, 24)));
    assert_picture(&grid, "top-120x24.txt", wide);
}

#[test]
fn a_goal_opens_over_either_view() {
    let jam = jam();
    let open = [Page::Goal("dark-mode".into())];
    let grid = super::draw(&jam, &sized(&jam, (80, 24)), &open).grid;
    let expected = include_str!("../../tests/texts/top-goal.txt");
    assert_picture(&grid, "top-goal.txt", expected);

    // In a box, with the view around it
    let grid = super::draw(&jam, &look(&jam), &open).grid;
    let below = draw(&jam);
    find(&grid, "┤ GOAL ├");
    find(
        &grid,
        "git -C /path/to/dark-mode diff main...pefleet/dark-mode",
    );
    let (text, below) = (grid.text(), below.text());
    let lines: Vec<_> = text.lines().zip(below.lines()).collect();
    assert!(lines[..10].iter().all(|(now, before)| now == before));
    assert!(
        lines[lines.len() - 4..]
            .iter()
            .all(|(now, before)| now == before)
    );

    // With little room, what to type stays and the reason gets shorter.
    let grid = super::draw(&jam, &sized(&jam, (60, 9)), &open).grid;
    find(&grid, "pefleet accept dark-mode");
    assert!(line_with(&grid, " ...").len() <= 60);
    assert!(!grid.text().contains("visits"));
    // It can go while it is open.
    let gone = [Page::Goal("gone".into())];
    let grid = super::draw(&jam, &sized(&jam, (80, 24)), &gone).grid;
    find(&grid, " gone   is not in the queue any more");
}

#[test]
fn a_goal_says_what_it_waits_for_and_what_it_does() {
    let mut jam = jam();
    let worker = json!({"name": "pf-faq", "terminal": "x", "look": "look at '=pf-faq'"});
    let faq = goals_of(&mut jam)
        .iter_mut()
        .find(|goal| goal["goal"] == "faq");
    faq.unwrap()["worker"] = worker;
    let open = |name: &str| {
        let page = [Page::Goal(name.into())];
        super::draw(&jam, &sized(&jam, (80, 24)), &page).grid
    };
    let mut limited = jam.clone();
    let faq = goals_of(&mut limited)
        .iter_mut()
        .find(|goal| goal["goal"] == "faq");
    let since = jam["as_of"].as_i64().unwrap() - 7200;
    faq.unwrap()["usage_limit"] = json!({"since": since, "until": null, "again_at": since + 9000,
        "text": "the agent has reached its usage limit"});
    let page = [Page::Goal("faq".into())];
    let faq = super::draw(&limited, &sized(&limited, (80, 24)), &page).grid;
    find(&faq, "(usage limit 2h00)");
    find(&faq, "LIMIT    the agent has reached its usage limit");
    let all = super::draw(&limited, &sized(&limited, (190, 44)), &[]).grid;
    find(&all, "usage limit 2h00");
    assert!(!all.text().contains("quiet 4m"));

    let faq = open("faq");
    find(&faq, "DOES     bash Run the tests (quiet 4m)");
    find(&faq, "LOOK     look at '=pf-faq'");
    let waits = "WAITS    suite, which dark-mode has; land, which dark-mode has";
    find(&open("cart"), waits);
    find(&open("delivery-times"), "WAITS    wish-list; login");
}

#[test]
fn the_focus_is_the_last_fact_of_the_first_line() {
    let mut jam = jam();
    let before = line_with(&small(&jam), "slots");
    jam["focus"] = json!(["fixes", "inbox"]);
    let wide = (120, 24);
    let line = line_with(&picture(&jam, &sized(&jam, wide)), "slots");
    assert!(line.contains("focus fixes, inbox"), "{line}");
    find(&draw(&jam), "│ focus fixes, inbox");
    // It goes first if there is no room, and as a whole.
    jam["focus"] = json!(["fixes", "inbox", "a-theme-with-a-long-name", "another-one"]);
    assert_eq!(line_with(&small(&jam), "slots"), before);
    // Each of several queues has its own.
    let mut web = jam.clone();
    web["queue"] = json!({"name": "web", "home": "/a/web/.pefleet", "call": "pefleet"});
    jam["queue"] = json!({"name": "app", "home": "/a/app/.pefleet", "call": "pefleet"});
    let all = merged(&[&web, &jam], 0);
    assert!(!picture(&all, &sized(&all, wide)).text().contains("focus"));
    assert!(!draw(&all).text().contains("focus"));
}

#[test]
fn a_goal_says_its_theme_and_the_place_of_that() {
    let mut jam = jam();
    let mut opened = |theme: Value, place: Value| {
        let mut goals = goals_of(&mut jam).iter_mut();
        let cart = goals.find(|goal| goal["goal"] == "cart").unwrap();
        (cart["theme"], cart["focus_place"]) = (theme, place);
        let page = [Page::Goal("cart".into())];
        super::draw(&jam, &sized(&jam, (80, 24)), &page).grid
    };
    for place in ["1st", "2nd", "3rd", "4th", "12th", "21st"] {
        let number: i64 = place[..place.len() - 2].parse().unwrap();
        let text = format!("THEME    inbox, {place} in focus");
        find(&opened("inbox".into(), number.into()), &text);
    }
    let docs = line_with(&opened("docs".into(), Value::Null), "THEME");
    assert_eq!(docs.trim(), "THEME    docs");
    let none = opened(Value::Null, Value::Null);
    assert!(!none.text().contains("THEME"));
}

#[test]
fn each_reason_to_wait_is_there_once() {
    let mut jam = jam();
    jam["slots"]["taken"] = json!(1);
    for goal in goals_of(&mut jam) {
        if goal["goal"] == "stock-on-demand" {
            goal["waits_for"] =
                json!([{"kind": "slot", "resource": null, "goals": [], "step": null}]);
        } else if goal["status"] == "waiting" {
            for wait in goal["waits_for"].as_array_mut().unwrap() {
                wait["kind"] = json!("turn");
                wait["goals"] = json!(["stock-on-demand"]);
            }
        }
    }
    // Fewer goals at work, so that all has room
    goals_of(&mut jam).retain(|goal| goal["status"] != "running");
    let text = small(&jam).text();
    let expected = "\
 WAITING 10
  for a slot: stock-on-demand
  for suite, behind stock-on-demand: cart  tags  news  search  images  export
    login  vouchers  gift-cards
";
    assert!(text.contains(expected), "{text}");
    assert!(text.contains("slots 1/6"), "{text}");
}

#[test]
fn the_small_view_says_what_is_missing() {
    let mut jam = jam();
    jam["daemon"] = Value::Null;
    jam["resources"] = json!([]);
    let grid = small(&jam);
    assert_eq!(ink(&grid, "NO DAEMON"), RED);
    find(&grid, "NEEDS YOU 2");
    find(
        &grid,
        "  no daemon runs, and 29 goals are open. Start it with: pefleet run",
    );

    let empty = json!({"as_of": 1797172200, "daemon": null, "goals": []});
    let grid = small(&empty);
    let first = grid.text().lines().next().unwrap().to_string();
    assert!(first.starts_with(" pefleet   no goals. Add one: pefleet add ID \"what to do\""));
    assert!(!grid.text().contains("NEEDS YOU"));

    // There are goals, they are only done.
    let mut done = empty.clone();
    done["goals"] = json!([{"id": "a", "status": "done"}]);
    let first = small(&done).text().lines().next().unwrap().to_string();
    assert!(
        first.starts_with(" pefleet   nothing open. Add a goal: pefleet add ID"),
        "{first}"
    );

    let mut broken = empty.clone();
    broken["queue"]["problem"] = json!("it ends in the middle");
    broken["slots"]["taken"] = Value::Null;
    let grid = small(&broken);
    find(&grid, "NO QUEUE");
    find(&grid, "the queue cannot be read: it ends in the middle");

    let old = Look {
        age: 7300,
        ..sized(&jam, (80, 24))
    };
    assert_eq!(ink(&picture(&jam, &old), "as it was 2h01 ago"), AMBER);
    // Less of it where there is less room
    let old = Look {
        size: (40, 8),
        ..old
    };
    find(&picture(&jam, &old), "NO DAEMON     2h01 ago  22:48");
}

#[test]
fn a_goal_is_in_one_part_of_the_small_view() {
    let mut jam = jam();
    let goals = goals_of(&mut jam);
    // At a dialog, at a gate that asks its conditions, and with a check
    let need =
        json!({"why": "dialog", "since": 1797202000, "text": "x", "gate": null, "commit": null});
    goals[1]["needs_person"] = need;
    goals[2]["status"] = json!("gate");
    goals[2]["step"] = json!("review");
    goals[4]["busy_with"] = json!("check");
    let grid = small(&jam);
    find(&grid, "NEEDS YOU 2");
    find(&grid, "RUNNING 5");
    let text = grid.text();
    assert_eq!(text.matches("tax-rules").count(), 1, "{text}");
    assert!(line_with(&grid, "tax-rules").contains("?○◇○"), "{text}");
    find(&grid, "answer in the worker's terminal, it asks something");
    assert!(line_with(&grid, "catalog").contains("●●◆○"), "{text}");
    assert!(
        line_with(&grid, "mail-queue").ends_with("on a check"),
        "{text}"
    );
}

#[test]
fn with_less_room_the_numbers_and_the_reasons_stay() {
    let jam = jam();
    let at = |width, height| picture(&jam, &sized(&jam, (width, height))).text();
    // What goes first, one after the other
    let has = |text: &str| {
        [
            "22:47 cart",
            "\n\n RUNNING",
            "price-list",
            "catalog",
            "gift-cards",
            "quiet 4m",
        ]
        .map(|what| text.contains(what))
    };
    for (height, left) in [
        (24, [true; 6]),
        (22, [false, true, true, true, true, true]),
        (18, [false, false, true, true, true, true]),
        (16, [false, false, false, true, true, true]),
        (13, [false, false, false, false, true, true]),
        (11, [false, false, false, false, false, true]),
        (8, [false; 6]),
    ] {
        let text = at(80, height);
        assert_eq!(has(&text), left, "{height}\n{text}");
    }
    for width in [40, 60, 80, 110, 200] {
        for height in 8..38 {
            let text = at(width, height);
            assert_eq!(text.lines().count(), height);
            for what in [
                "NEEDS YOU 1",
                "parked: check",
                "RUNNING 6",
                "WAITING 10   for suite",
                "NEXT 12",
                " quit",
            ] {
                assert!(text.contains(what), "{what} {width}x{height}\n{text}");
            }
        }
    }
    let text = at(39, 20);
    assert!(text.contains("needs 40 x 8. This is 39 x 20"), "{text}");
    assert!(at(80, 7).contains("needs 40 x 8"));
}

/// Press keys, and return the picture after the last one
fn press(object: &Value, size: (usize, usize), person: &mut Person, keys: &[Key]) -> Picture {
    let draw = |person: &Person| {
        let look = Look {
            chosen: person.chosen.as_ref(),
            ..sized(object, size)
        };
        super::draw(object, &look, &person.pages)
    };
    for key in keys {
        let choices = draw(person).choices;
        person.press(*key, &choices);
    }
    draw(person)
}

#[test]
fn the_choice_goes_through_all_that_is_shown() {
    let object = object();
    let names = |size| -> Vec<String> {
        let choices = press(&object, size, &mut Person::default(), &[]).choices;
        let names = choices.iter().map(|choice| match choice {
            Choice::Goal(goal) => goal.clone(),
            Choice::More(part) => format!("{part:?}"),
        });
        names.collect()
    };
    // NEEDS YOU, WORKERS and QUEUE, each goal once
    let all = [
        "pager", "upload", "search", "checkout", "import", "tags", "export", "theme",
    ];
    assert_eq!(names((190, 60))[..8], all);
    assert_eq!(names((80, 24))[..8], all);
    for size in [(150, 44), (80, 24)] {
        let mut person = Person::default();
        // Nothing is chosen at first, and it stops at both ends.
        assert_eq!(person.chosen, None);
        let grid = press(
            &object,
            size,
            &mut person,
            &[Key::Enter, Key::Down, Key::Up],
        )
        .grid;
        assert_eq!(person.chosen, Some(Choice::Goal("pager".into())));
        assert_eq!(behind(&grid, "pager"), INK);
        assert_ne!(behind(&grid, "upload"), INK);
        press(&object, size, &mut person, &[Key::Down; 40]);
        assert_ne!(person.chosen, Some(Choice::Goal("pager".into())));
        // Without a page to close, the choice goes away.
        press(&object, size, &mut person, &[Key::Escape]);
        assert_eq!(person.chosen, None);
    }
}

#[test]
fn a_diff_is_that_of_the_goal_that_is_open_or_chosen() {
    let object = object();
    let size = (80, 24);
    let mut person = Person::default();
    let mut goal = |keys: &[Key]| {
        let choices = press(&object, size, &mut person, keys).choices;
        let nothing = person.goal(&[]).map(String::from);
        (person.goal(&choices).map(String::from), nothing)
    };
    let pager = Some("pager".to_string());
    assert_eq!(goal(&[]), (None, None));
    // One that has gone from the view is not meant.
    assert_eq!(goal(&[Key::Down]), (pager.clone(), None));
    assert_eq!(goal(&[Key::Enter]), (pager.clone(), pager));
    assert_eq!(goal(&[Key::Char('?')]), (None, None));
}

#[test]
fn nothing_but_a_diff_comes_out_of_the_object() {
    let of = |words: Value| {
        let goal = json!({ "diff": words });
        super::object::diff(&goal).map(|(dir, between)| format!("{dir} {between}"))
    };
    let good = json!(["git", "-C", "/w", "diff", "main...b"]);
    assert_eq!(of(good), Some("/w main...b".into()));
    for other in [
        json!(null),
        json!(["sh", "-C", "/w", "diff", "main...b"]),
        json!(["git", "-C", "/w", "push", "main...b"]),
        json!(["git", "-C", "/w", "diff", "--output=/w/f"]),
        json!(["git", "-C", "/w", "diff", "main...b", "x"]),
    ] {
        assert_eq!(of(other.clone()), None, "{other}");
    }
}

#[test]
fn the_last_line_has_room_for_all_of_its_keys() {
    let object = object();
    for (size, many, has_diff) in [
        ((110, 38), true, true),
        ((62, 24), true, true),
        ((61, 24), true, false),
        ((50, 24), false, true),
        ((49, 24), false, false),
    ] {
        let look = Look {
            many,
            ..sized(&object, size)
        };
        let text = picture(&object, &look).text();
        let last = text.lines().last().unwrap();
        assert!(last.ends_with(" quit"), "{size:?}: {last}");
        assert_eq!(last.contains("diff"), has_diff, "{size:?}: {last}");
    }
}

#[test]
fn a_choice_stays_with_its_goal() {
    let mut object = object();
    let size = (80, 24);
    let mut person = Person::default();
    press(&object, size, &mut person, &[Key::Down, Key::Down]);
    assert_eq!(person.chosen, Some(Choice::Goal("upload".into())));
    // Another goal comes before it, and then it goes away.
    let mut first = object["goals"][5].clone();
    first["goal"] = json!("first");
    first["needs_person"]["since"] = json!(1);
    goals_of(&mut object).insert(0, first);
    press(&object, size, &mut person, &[Key::Enter]);
    assert_eq!(person.pages, [Page::Goal("upload".into())]);
    // Below what is open, nothing moves.
    press(&object, size, &mut person, &[Key::Down, Key::Escape]);
    assert_eq!(person.chosen, Some(Choice::Goal("upload".into())));
    goals_of(&mut object).retain(|goal| goal["goal"] != "upload");
    press(&object, size, &mut person, &[Key::Down]);
    assert_eq!(person.chosen, Some(Choice::Goal("first".into())));
}

#[test]
fn what_has_no_room_can_be_opened_alone() {
    let jam = jam();
    for (size, name, part) in [
        ((80, 16), "NEXT 12", Part::Next),
        ((80, 14), "+3", Part::Running),
        ((120, 24), "+5", Part::Next),
        ((110, 38), "more", Part::Queue),
    ] {
        let mut person = Person::default();
        let more = Choice::More(part);
        while person.chosen.as_ref() != Some(&more) {
            let before = person.chosen.clone();
            press(&jam, size, &mut person, &[Key::Down]);
            assert_ne!(person.chosen, before, "{part:?} cannot be chosen");
        }
        let grid = press(&jam, size, &mut person, &[]).grid;
        assert_eq!(behind(&grid, name), INK, "{part:?}");
        let alone = press(&jam, size, &mut person, &[Key::Enter]);
        assert_eq!(person.pages, [Page::Part(part)]);
        let goals = match part {
            Part::Running => 6,
            Part::Next => 12,
            _ => 22,
        };
        assert_eq!(alone.choices.len(), goals, "{part:?}");
        // The last one comes into view when it is chosen, and opens.
        let grid = press(&jam, size, &mut person, &[Key::Down; 30]).grid;
        let Some(Choice::Goal(last)) = person.chosen.clone() else {
            panic!("{:?}", person.chosen);
        };
        assert_eq!(behind(&grid, &format!("  {last}")[2..]), INK);
        press(&jam, size, &mut person, &[Key::Enter]);
        assert_eq!(person.pages, [Page::Part(part), Page::Goal(last)]);
        press(&jam, size, &mut person, &[Key::Escape, Key::Escape]);
        assert_eq!((person.chosen, person.pages), (Some(more), vec![]));
    }
}

#[test]
fn the_help_fits_and_names_the_keys_of_the_view() {
    let object = object();
    for (size, has_past) in [((80, 24), false), ((150, 44), true)] {
        let mut person = Person::default();
        let text = press(&object, size, &mut person, &[Key::Char('?')])
            .grid
            .text();
        assert_eq!(text.contains("TRACE and FLOW"), has_past, "{text}");
        assert!(text.contains("the worker asks something"), "{text}");
        press(&object, size, &mut person, &[Key::Char('?')]);
        assert!(person.pages.is_empty());
    }
}

#[test]
fn without_colors_letters_say_which_step_it_is() {
    let object = object();
    let plain = Look {
        colors: false,
        ..look(&object)
    };
    let grid = picture(&object, &plain);
    let row = line_with(&grid, "│ theme");
    // Each stay at a step begins with its letter. Waiting and being parked have their own characters.
    assert!(
        row.contains("i━") && row.contains("━s━") && row.contains("r▒") && row.contains("▒··"),
        "{row}"
    );
    assert!(line_with(&grid, "│ upload").contains("━××"), "{row}");
    find(&grid, "i━ impl");
    find(&grid, "r▒ review");

    let flow = Look { span: 2, ..plain };
    let grid = picture(&object, &flow);
    for legend in ["d design", "i impl", ". waiting", "! parked", "r review"] {
        find(&grid, legend);
    }
    assert!(!grid.text().contains('▀'), "{}", grid.text());
    find(&grid, "ddddiiii");
    find(&grid, "rrrr");
}

#[test]
fn only_ascii_is_left_if_the_terminal_can_show_no_more() {
    let (object, jam) = (object(), jam());
    for object in [&object, &jam] {
        for size in [(150, 44), (120, 24), (80, 24)] {
            for span in 0..SPANS.len() {
                for pages in [&[][..], &[Page::Help], &[Page::Goal("dark-mode".into())]] {
                    let look = Look {
                        signs: Signs::ASCII,
                        span,
                        still: false,
                        ..sized(object, size)
                    };
                    let text = super::draw(object, &look, pages).grid.text();
                    // What a worker has written stays as it is.
                    let other = text.replace('✅', "").chars().find(|ch| !ch.is_ascii());
                    assert_eq!(other, None, "{text}");
                }
            }
        }
    }
    let ascii = Look {
        signs: Signs::ASCII,
        ..look(&object)
    };
    let grid = picture(&object, &ascii);
    for what in [
        "* at work  o waiting",
        "! upload",
        "+- bash",
        "3/4",
        ".:| ||| :||",
    ] {
        find(&grid, what);
    }
    // FLOW is made of whole cells then, which have only a background.
    let grid = picture(&object, &Look { span: 2, ..ascii });
    let (x, y) = find(&grid, "design  ");
    let legend = grid.cell(x - 2, y).unwrap();
    assert_eq!((legend.ch, legend.bg), (' ', BLUE));
}

#[test]
fn a_goal_in_two_parts_does_not_stop_the_choice() {
    let mut jam = jam();
    // Its check does not end, so it needs a person and waits all the same.
    let need = json!({"why": "check", "since": null, "text": "x", "gate": null, "commit": null});
    let goals = goals_of(&mut jam);
    let cart = goals.iter_mut().find(|goal| goal["goal"] == "cart");
    cart.unwrap()["needs_person"] = need;
    let mut person = Person::default();
    for size in [(80, 24), (120, 24)] {
        press(&jam, size, &mut person, &[Key::Down; 40]);
        let chosen = person.chosen.take();
        let last = press(&jam, size, &mut person, &[]).choices.pop();
        assert_eq!(chosen, last);
    }
}

#[test]
fn enter_opens_only_what_is_marked() {
    let mut object = object();
    let mut person = Person::default();
    press(&object, (80, 24), &mut person, &[Key::Down]);
    goals_of(&mut object).retain(|goal| goal["goal"] != "pager");
    press(&object, (80, 24), &mut person, &[Key::Enter]);
    assert_eq!(person.pages, []);
}

#[test]
fn many_reasons_leave_room_for_the_rest() {
    let mut jam = jam();
    let mut n = 0;
    for goal in goals_of(&mut jam) {
        if goal["status"] == "waiting" {
            goal["waits_for"][0]["goals"] = json!([format!("somebody-{n}")]);
            goal["waits_for"].as_array_mut().unwrap().truncate(1);
            n += 1;
        }
    }
    for width in [40, 80] {
        for height in 8..24 {
            let text = picture(&jam, &sized(&jam, (width, height))).text();
            for what in ["NEEDS YOU 1", "RUNNING 6", "WAITING 10", "NEXT 12", " quit"] {
                assert!(text.contains(what), "{what} {width}x{height}\n{text}");
            }
            let shown = text.matches("for suite").count() + text.matches("for land").count();
            if shown < 10 {
                let left = format!("{} more reasons", 10 - shown);
                let all = text.contains("for 10 reasons");
                assert!(all || text.contains(&left), "{left}\n{text}");
            }
        }
    }
}

#[test]
fn what_is_open_says_if_it_is_not_all() {
    let jam = jam();
    for page in [Page::Help, Page::Goal("dark-mode".into())] {
        let at = |size| {
            let look = sized(&jam, size);
            super::draw(&jam, &look, std::slice::from_ref(&page))
                .grid
                .text()
        };
        assert!(at((40, 8)).contains("more lines need a"), "{}", at((40, 8)));
        assert!(!at((80, 24)).contains("more lines"));
        // All columns of the times or none
        assert!(!at((50, 24)).contains("visits"));
    }
}

#[test]
fn a_thousand_goals_have_their_number() {
    let mut jam = jam();
    let goals = goals_of(&mut jam);
    let next = goals.last().unwrap().clone();
    for n in 0..1500 {
        let mut goal = next.clone();
        goal["goal"] = json!(format!("goal-{n}"));
        goals.push(goal);
    }
    for width in 60..200 {
        let text = picture(&jam, &sized(&jam, (width, 24))).text();
        let mut more = text.lines().filter_map(|line| line.rsplit_once('+'));
        let more = more.next_back().unwrap().1;
        assert!(more.parse::<usize>().is_ok(), "{width} {more:?}\n{text}");
    }
}

#[test]
fn a_letter_for_a_step_cannot_steer_the_terminal() {
    let text = include_str!("../../tests/texts/top.json").replace("\"impl\"", "\"\\u001bimpl\"");
    let object: Value = serde_json::from_str(&text).unwrap();
    for span in 0..SPANS.len() {
        let plain = Look {
            colors: false,
            span,
            ..look(&object)
        };
        assert!(!picture(&object, &plain).text().contains('\u{1b}'));
    }
}

#[test]
fn quick_decisions_come_first_among_what_needs_a_person() {
    let order = |object: &Value| {
        let needs = super::panels::needs(object);
        let goals = needs.iter().filter_map(|need| need.goal);
        let names = goals.map(|goal| goal["goal"].as_str().unwrap().to_string());
        names.collect::<Vec<_>>()
    };
    let mut object = object();
    let before = order(&object);
    let last = before.last().unwrap().clone();
    assert!(before.len() > 1);
    let goals = object["goals"].as_array_mut().unwrap();
    let goal = goals.iter_mut().find(|goal| goal["goal"] == *last).unwrap();
    goal["needs_person"]["quick_decision"] = json!(true);
    assert_eq!(order(&object)[0], last);
    assert_eq!(order(&object)[1..], before[..before.len() - 1]);
    find(&draw(&object), " quick ");
    find(&small(&object), "quick");
}

#[test]
fn a_quick_decision_that_holds_up_others_stays_inside_of_the_panel() {
    let mut object = object();
    let goals = (0..12).map(|n| {
        let name = format!("search-results-tags-{n:02}");
        json!({"goal": name, "status": "gate", "step": "decide", "steps": [], "holds_up": ["a", "b", "c"],
            "needs_person": {"why": "gate", "since": 1797165000, "text": "", "gate": "decide", "commit": null,
                "quick_decision": true}})
    });
    object["goals"] = goals.collect();
    for (width, has_room) in [(110, false), (140, true)] {
        let grid = picture(&object, &sized(&object, (width, 38)));
        let text = grid.text();
        let (_, y) = find(&grid, " quick ");
        assert_eq!(grid.cell(width - 1, y).unwrap().ch, '│', "{text}");
        let line = text.lines().nth(y).unwrap();
        assert_eq!(line.contains("holds up 3"), has_room, "{text}");
        assert_eq!(line.contains("hold"), has_room, "{text}");
    }
}

#[test]
fn gates_where_others_have_the_next_move_are_counted_apart_from_what_needs_you() {
    let mut object = object();
    let goals = object["goals"].as_array_mut().unwrap();
    let pager = goals
        .iter_mut()
        .find(|goal| goal["goal"] == "pager")
        .unwrap();
    pager["waits_elsewhere"] = json!("others");
    let grid = draw(&object);
    find(&grid, "NEEDS YOU 1");
    find(&grid, "1 waits for others or its worker");
    find(&small(&object), "NEEDS YOU 1  +1 elsewhere");

    let goals = object["goals"].as_array_mut().unwrap();
    for goal in goals.iter_mut() {
        if !goal["needs_person"].is_null() {
            goal["needs_person"]["why"] = json!("gate");
            goal["waits_elsewhere"] = json!("worker");
        }
    }
    let grid = draw(&object);
    find(&grid, "NOTHING NEEDS YOU");
    find(&grid, "2 wait for others or their worker");
    find(&small(&object), "NOTHING NEEDS YOU  +2 elsewhere");

    // A worker at a dialog on its errand needs the person, whatever the key says.
    let goals = object["goals"].as_array_mut().unwrap();
    let pager = goals
        .iter_mut()
        .find(|goal| goal["goal"] == "pager")
        .unwrap();
    pager["needs_person"]["why"] = json!("dialog");
    find(&draw(&object), "NEEDS YOU 1");
}
