//! The names that docs/STABILITY.md promises: each one in `tests/promised/names*.json` is still there, what programs
//! read has the same types, and the pages name it. A name may be added at any time. If one of these tests fails because
//! something was renamed or removed, keep the old name beside the new one. The files never change once they were in a
//! release. `outside/promised.rs` is about what the names do.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::common::{
    DAY, Session, Stage, now, promised, put, read, repository, root, run, script, write,
};
use pefleet::history;
use pefleet::state::{self, Ask, Sessions};
use pefleet_kernel::Queue;
use serde_json::{Value, json};

/// What the names of the files begin with and end with. For each of these, there is a test that takes all of them.
const KINDS: [(&str, &str); 6] = [
    ("adapter", ".sh"),
    ("check", ".sh"),
    ("names", ".json"),
    ("script", ".sh"),
    ("steps", ".json"),
    ("watcher", ".sh"),
];

/// The files with names
fn all_names() -> Vec<Value> {
    let files = promised("names", ".json").into_iter();
    files
        .map(|(_, text)| serde_json::from_str(&text).unwrap())
        .collect()
}

/// The names below such a key, from all files
fn names(key: &str) -> Vec<String> {
    let mut names = Vec::new();
    for file in all_names() {
        names.extend(words(&file[key]));
    }
    assert!(!names.is_empty(), "no {key}");
    names
}

fn words(list: &Value) -> Vec<String> {
    let list = list.as_array().into_iter().flatten();
    list.map(|name| name.as_str().unwrap().into()).collect()
}

#[test]
fn every_file_has_a_test() {
    for file in fs::read_dir(root().join("crates/pefleet/tests/promised")).unwrap() {
        let name = file.unwrap().file_name().into_string().unwrap();
        let mut kinds = KINDS.iter();
        let known = kinds.any(|(begin, end)| name.starts_with(begin) && name.ends_with(end));
        assert!(
            known,
            "nothing tests {name}. Its name has to begin like that of another file"
        );
    }
}

/// What these names do is in the hands of `outside/promised.rs`, which runs the files in which they are.
#[test]
fn a_script_or_steps_use_every_name() {
    let all = |begin: &str, end: &str| -> String {
        let files = promised(begin, end).into_iter();
        files.map(|(_, text)| text + "\n").collect()
    };
    let scripts = all("script", ".sh").replace('"', "");
    let has = |word: &str| scripts.split_whitespace().any(|found| found == word);
    for file in all_names() {
        for (command, options) in file["commands"].as_object().into_iter().flatten() {
            let called = ["did", "refused", "pefleet"].map(|by| format!("{by} {command}"));
            let called = called.iter().any(|call| {
                let mut rest = scripts.split(call.as_str()).skip(1);
                rest.any(|rest| rest.starts_with(|c: char| c.is_whitespace() || c == ')'))
            });
            assert!(called, "no script calls {command}");
            for option in words(options) {
                assert!(has(&option), "no script has {option}");
            }
        }
    }

    let files = promised("steps", ".json").into_iter();
    let mut paths = BTreeMap::new();
    for (_, text) in files {
        for step in serde_json::from_str::<Vec<Value>>(&text).unwrap() {
            walk("", &step, &mut paths);
        }
    }
    for key in names("steps") {
        assert!(paths.contains_key(&key), "no steps have {key}");
    }
    let steps = all("steps", ".json");
    for name in names("placeholders") {
        assert!(
            steps.contains(&format!("{{{{{name}}}}}")),
            "no steps have {name}"
        );
    }
}

#[test]
fn every_pipeline_is_still_there() {
    for name in names("pipelines") {
        let file = root().join(format!("pipelines/{name}.json"));
        let steps: Vec<Value> = serde_json::from_str(&read(&file)).unwrap();
        let gate = steps.iter().rposition(|step| step["type"] == "gate");
        let gate = gate.unwrap_or_else(|| panic!("{name} has no gate"));
        // What lands on the trunk does so after the gate, and nothing does in the others.
        assert_eq!(name.ends_with("-trunk"), gate + 1 < steps.len(), "{name}");
    }
}

/// The text of every file below a directory
fn texts(dir: &Path) -> String {
    let mut all = String::new();
    for file in fs::read_dir(dir).unwrap() {
        let path = file.unwrap().path();
        all += &if path.is_dir() {
            texts(&path)
        } else {
            read(&path)
        };
    }
    all
}

#[test]
fn extensions_still_get_every_variable() {
    let stage = Stage::new();
    repository(&stage.dir.join("repo"));
    put(&stage, &json!([]));
    let file = stage.dir.join("repo/show");
    script(
        &file,
        "#!/usr/bin/env bash\nenv > \"$PEFLEET_HOME/../seen\"",
    );
    let outcome = run(&stage, "herdr", &["extension", "run", "./show"], "");
    assert_eq!(outcome.code, Some(0), "{}{}", outcome.out, outcome.err);
    let seen = read(&stage.dir.join("seen"));
    let seen: BTreeSet<&str> = seen
        .lines()
        .filter_map(|line| Some(line.split_once('=')?.0))
        .collect();
    for name in names("variables") {
        assert!(seen.contains(&*name), "no {name}");
    }
    // Shipped extensions read their settings by themselves.
    let extensions = texts(&root().join("extensions"));
    let world = read(&root().join("crates/pefleet-extensions/src/world.rs"));
    for name in names("settings") {
        let start = format!("${{{name}");
        let mut places = extensions.split(&start).skip(1);
        let mut read = places.any(|rest| rest.starts_with([':', '-', '}']));
        // One that is written in Rust has its settings in the small file that starts it. That the program knows the same
        // ones is tested in crates/pefleet-extensions.
        read |= extensions.contains(&format!("\n#   {name} "));
        // A setting of pefleet that the program reads, such as PEFLEET_GH, is read in world.rs.
        read |= world.contains(&format!("\"{name}\""));
        assert!(seen.contains(&*name) || read, "nothing knows {name}");
    }
}

// --- What programs read -----------------------------------------------------------

/// The types that were found at each place, such as `goals[].status`
type Types = BTreeMap<String, BTreeSet<&'static str>>;

fn walk(path: &str, value: &Value, types: &mut Types) {
    let kind = match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    };
    types.entry(path.into()).or_default().insert(kind);
    if let Value::Array(all) = value {
        for one in all {
            walk(&format!("{path}[]"), one, types);
        }
    }
    for (key, value) in value.as_object().into_iter().flatten() {
        let dot = if path.is_empty() { "" } else { "." };
        walk(&format!("{path}{dot}{key}"), value, types);
    }
}

/// The keys of an object that the names ask for and that are not there, also in the objects inside of it
fn missing(object: &Value, promised: &Types) -> Vec<String> {
    let mut missing = Vec::new();
    for path in promised.keys() {
        let (above, key) = path.rsplit_once('.').unwrap_or(("", path));
        if key.ends_with("[]") {
            continue;
        }
        for parent in at(object, above) {
            if parent
                .as_object()
                .is_some_and(|keys| !keys.contains_key(key))
            {
                missing.push(path.clone());
            }
        }
    }
    missing
}

/// Everything at a place such as `goals[].steps[]`
fn at<'a>(object: &'a Value, path: &str) -> Vec<&'a Value> {
    let mut found = vec![object];
    for key in path.split('.').filter(|key| !key.is_empty()) {
        let name = key.trim_end_matches("[]");
        found = found
            .into_iter()
            .filter_map(|value| value.get(name))
            .collect();
        if key.ends_with("[]") {
            let lists = found.into_iter().filter_map(Value::as_array);
            found = lists.flatten().collect();
        }
    }
    found
}

/// What docs/STABILITY.md lists below a command as output that can still change, one line for each key or event
fn can_change(command: &str) -> Vec<String> {
    let page = read(&root().join("docs/STABILITY.md"));
    let (_, section) = page
        .split_once("\n### Output that can still change\n")
        .unwrap();
    let (section, _) = section.split_once("\n## ").unwrap();
    let lines = section.lines();
    let mut below = lines.skip_while(|line| *line != format!("- `{command}`"));
    below.next();
    let below = below.map_while(|line| line.strip_prefix("  - "));
    below.map(String::from).collect()
}

/// The places of the keys in that list, such as `goals[].from`
fn keys_that_can_change(command: &str) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for line in can_change(command) {
        let Some(key) = line.strip_prefix("the key `") else {
            continue;
        };
        let (key, place) = key.split_once('`').unwrap();
        let above = match place {
            "" => "",
            " of a goal" => "goals[].",
            " in `needs_person` of a goal" => "goals[].needs_person.",
            _ => panic!("{command}: add the place in {line:?} to this `match`"),
        };
        keys.insert(format!("{above}{key}"));
    }
    keys
}

/// Each key that a command has printed is either in a file with names or in the list on the page.
#[track_caller]
fn promised_or_listed(command: &str, seen: &Types) {
    // The pages promise these, but no file has them yet.
    let only_on_the_page: &[&str] = match command {
        "state" => &["disk", "queue.sandbox"],
        _ => &[],
    };
    let listed = keys_that_can_change(command);
    let mut promised = BTreeSet::new();
    for file in all_names() {
        let keys = file["output"][command].as_object().into_iter().flatten();
        promised.extend(keys.map(|(path, _)| path.clone()));
    }
    for path in &listed {
        assert!(!promised.contains(path), "{command}: {path} is promised");
        assert!(seen.contains_key(path), "{command} has no {path}");
    }
    let inside = |path: &str, key: &str| {
        let rest = path.strip_prefix(key);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[']))
    };
    let open = seen.keys().filter(|path| {
        let listed = listed.iter().map(String::as_str);
        let mut known = listed.chain(only_on_the_page.iter().copied());
        let is_key = !path.is_empty() && !path.ends_with("[]");
        is_key && !promised.contains(*path) && !known.any(|key| inside(path, key))
    });
    let open: Vec<_> = open.collect();
    assert!(
        open.is_empty(),
        "{command}: {open:?} is neither promised nor listed. Add it to \"Output that can still change\" in \
         docs/STABILITY.md or, to promise it, to a new names-*.json"
    );
}

/// Compare what a command has printed with all that was promised about it. `null` alone shows nothing, so each other
/// type has to be among the examples.
#[track_caller]
fn compare(command: &str, printed: &[Value]) {
    let mut seen = Types::new();
    for object in printed {
        walk("", object, &mut seen);
    }
    let mut compared = false;
    for file in all_names() {
        let Some(output) = file["output"].get(command) else {
            continue;
        };
        compared = true;
        let mut promised = Types::new();
        for (path, types) in output.as_object().unwrap() {
            let known = ["string", "number", "boolean", "array", "object", "null"];
            let types = words(types).into_iter();
            let types = types.map(|name| *known.iter().find(|kind| **kind == name).unwrap());
            promised.insert(path.clone(), types.collect());
        }
        for object in printed {
            let missing = missing(object, &promised);
            assert!(missing.is_empty(), "{command} has no {missing:?}: {object}");
        }
        for (path, types) in &promised {
            let found = seen.get(path).cloned().unwrap_or_default();
            let other: Vec<_> = found.difference(types).collect();
            assert!(other.is_empty(), "{command}: {path} can be {other:?} now");
            let unseen: Vec<_> = types
                .difference(&found)
                .filter(|kind| **kind != "null")
                .collect();
            assert!(
                unseen.is_empty(),
                "{command}: no example has {unseen:?} at {path}"
            );
        }
    }
    assert!(compared, "nothing is promised about {command}");
    promised_or_listed(command, &seen);
}

/// Each line that a command prints
#[track_caller]
fn lines(stage: &Stage, words: &[&str]) -> Vec<Value> {
    let outcome = run(stage, "herdr", words, "");
    assert_eq!(outcome.code, Some(0), "{}", outcome.err);
    let lines = outcome.out.replace("NOW", "1").replace("COMMIT", "abc");
    let lines = lines
        .lines()
        .map(|line| serde_json::from_str(line).unwrap());
    lines.collect()
}

#[test]
fn gates_keeps_its_keys() {
    let stage = Stage::outside();
    let steps = json!([{"name": "impl", "prompt": "x"},
        {"name": "look", "type": "gate", "note": "read it", "hold": true}]);
    let bare = json!([{"name": "impl", "prompt": "x"}, {"name": "look", "type": "gate"}]);
    put(
        &stage,
        &json!([
            {"id": "a", "prompt": "x", "status": "gate", "step": 1, "steps": steps, "gate_since": 5,
                "from": {"item": "i", "url": "https://example.com/1"}, "fits": "it fits", "branch": "b", "worktree": "/w",
                "reached": {"look": {"at": 5, "commit": "abc"}}},
            {"id": "b", "prompt": "x", "status": "gate", "step": 1, "steps": bare, "gate_since": 5}
        ]),
    );
    let printed = lines(&stage, &["gates"]);
    assert_eq!(printed.len(), 2);
    compare("gates", &printed);
}

#[test]
fn times_keeps_its_keys() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([
            {"id": "a", "prompt": "x", "status": "park", "parked_at": 9, "times": {"since": 5, "at": 9, "step": "main",
                "state": "parked", "steps": {"main": {"visits": 1, "working": 4}}}},
            {"id": "b", "prompt": "x", "status": "pending"}
        ]),
    );
    compare("times --json", &lines(&stage, &["times", "--json"]));
    compare("times --json", &lines(&stage, &["times", "a", "--json"]));
}

#[test]
fn wait_keeps_its_keys_and_events() {
    let stage = Stage::new();
    put(&stage, &json!([]));
    let wait = ["wait", "--json", "--timeout-min", "0"];
    let mut printed = lines(&stage, &wait);
    // The log is how pefleet tells `wait`. Its form is not promised, so this can change.
    let entries = [
        "GATE a: 1/1 look",
        "OPEN a: 1/1 look without a person at abc (gate/small)",
        "PARK a: why",
        "DIALOG a: it asks",
        "READY a: completion conditions met",
        "DONE a",
        "WATCH a: ci: why",
        "ERRAND a: failed: gone",
        "WARN a: careful",
        "ERROR a: it crashed",
        "VERDICT ignored: v.json (why)",
        "KEEP a: why",
        "RUN finished: nothing left to do without a person ()",
    ];
    let entries = entries.map(|entry| format!("2026-12-13 10:00:00 {entry}\n"));
    write(&stage.home().join("pefleet.log"), &entries.concat());
    printed.extend(lines(&stage, &wait));
    // A daemon has been gone for a long time.
    let file = stage.home().join("wait.json");
    let mut position: Value = serde_json::from_str(&read(&file)).unwrap();
    position["gone_since"] = json!(now() - 3600);
    position["told_gone"] = json!(false);
    write(&file, &position.to_string());
    printed.extend(lines(&stage, &wait));

    compare("wait --json", &printed);
    let events: Vec<&str> = printed
        .iter()
        .map(|it| it["event"].as_str().unwrap())
        .collect();
    for name in names("events") {
        assert!(events.contains(&&*name), "no event {name}: {events:?}");
    }
}

/// A queue in which every key has something to say, built for a fixed time
#[test]
fn state_keeps_its_keys() {
    const NOW: i64 = DAY + 10_000;
    let stage = Stage::new();
    fs::create_dir(stage.home()).unwrap();
    let steps = json!([
        {"name": "impl", "prompt": "x", "resources": ["suite"]},
        {"name": "look", "type": "gate"}
    ]);
    let goal = |id: &str, status: &str, step: usize, state: Option<&str>, more: Value| {
        let mut goal =
            json!({"id": id, "prompt": "x", "status": status, "step": step, "steps": steps});
        if let Some(state) = state {
            let name = &steps[step]["name"];
            goal["times"] =
                json!({"since": DAY, "at": DAY + 9000, "step": name, "state": state, "steps": {}});
        }
        let keys = goal.as_object_mut().unwrap();
        keys.extend(more.as_object().unwrap().clone());
        goal
    };
    let session = stage.dir.join("busy.jsonl");
    let work = Session::new(9500, "0a1b").calls(9950, "t1", "Bash", json!({"command": "make"}));
    write(&session, &work.text());
    let place = json!({"token": "0a1b", "transcript_token": "0a1b", "started_at": DAY + 9000,
        "transcript": session, "branch": "b", "worktree": "/w", "workdir": "/w", "target": "main",
        "pane": "p1", "workspace": "server:pf-busy:1", "backend": "tmux", "from": {"item": "i", "url": "https://example.com/1"}, "fits": "it fits"});
    let at_gate =
        json!({"gate_since": DAY + 9000, "reached": {"look": {"at": DAY + 9000, "commit": "abc"}}});
    let errand = json!({"gate_since": DAY + 9000,
        "errand": {"key": "k", "watcher": "w", "text": "x", "at": DAY + 9500, "sent_at": DAY + 9501}});
    let goals = json!([
        goal("busy", "running", 0, Some("working"), place),
        goal("gate", "gate", 1, Some("gate"), at_gate),
        goal("errand", "gate", 1, Some("errand"), errand),
        goal("one", "waiting", 0, Some("waiting"), json!({})),
        goal("two", "waiting", 0, Some("waiting"), json!({})),
        goal("three", "waiting", 0, Some("waiting"), json!({})),
        goal(
            "after",
            "pending",
            0,
            None,
            json!({"after": ["gate@look", "busy@look"]})
        ),
        goal(
            "parked",
            "park",
            1,
            None,
            json!({"parked_at": DAY + 9000, "park_reason": "why"})
        ),
        goal("over", "done", 1, None, json!({"done_at": DAY + 9100})),
    ]);
    let moved = |at: i64, event: &str, was: Option<&str>, state: Option<&str>| {
        json!({"at": DAY + at, "event": event, "goal": "over", "was": was, "since": was.map(|_| DAY + 9000),
            "step": "look", "index": 1, "of": 2, "gate": true, "resources": [], "state": state})
    };
    let lines = [
        history::run(DAY + 8000, 42, "1.2.3", 2, &BTreeMap::new(), false),
        moved(9000, "arrive", Some("impl/working"), Some("gate")),
        moved(9100, "done", Some("look/gate"), None),
    ];
    history::append(&stage.home(), &lines).unwrap();
    let past = history::since(&stage.home(), 0).unwrap();
    let settings = stage.settings(&[]);
    let object = |queue: Result<&Queue, &String>, daemon, texts| {
        let ask = Ask {
            span: 3 * 3600,
            texts,
        };
        state::object(
            &settings,
            queue,
            &past,
            daemon,
            &mut Sessions::default(),
            NOW,
            &ask,
        )
    };
    let queue = Queue::from_json(json!({"goals": goals})).unwrap();
    let why = "cannot read queue.json".to_string();
    let printed = [
        object(Ok(&queue), Some(42), true),
        object(Ok(&queue), None, false),
        object(Err(&why), None, false),
    ];
    compare("state", &printed);
}

// --- The pages --------------------------------------------------------------------

/// The page that has the promise, and those that it links to
fn pages() -> String {
    let page = read(&root().join("docs/STABILITY.md"));
    let links = page.split("](").skip(1);
    let links = links.filter_map(|rest| rest.split([')', '#']).next());
    let files: BTreeSet<&str> = links
        .filter(|link| link.ends_with(".md") && !link.contains('/'))
        .collect();
    let linked = files
        .iter()
        .map(|file| read(&root().join("docs").join(file)));
    linked.fold(page.clone(), |all, page| all + "\n" + &page)
}

/// Every word in backticks
fn in_backticks(text: &str) -> BTreeSet<&str> {
    let mut code = BTreeSet::new();
    for line in text.lines() {
        for part in line.split('`').skip(1).step_by(2) {
            code.insert(part);
            let is_part = |c: char| !c.is_alphanumeric() && !matches!(c, '_' | '-');
            code.extend(part.split(is_part).filter(|word| !word.is_empty()));
        }
    }
    code
}

/// The last key of a path such as `goals[].status`
fn last(path: &str) -> String {
    let key = path.trim_end_matches("[]").rsplit('.').next().unwrap();
    key.trim_end_matches("[]").into()
}

/// The page itself has all steps, placeholders, pipelines, commands and options, and no other ones.
#[test]
fn the_page_and_the_files_promise_the_same() {
    let page = read(&root().join("docs/STABILITY.md"));
    let row = |begin: &str| page.lines().find(|line| line.starts_with(begin)).unwrap();
    let code = |text: &str| -> BTreeSet<String> {
        let parts = text.split('`').skip(1).step_by(2);
        parts.map(String::from).collect()
    };
    let placeholders = names("placeholders").into_iter();
    let placeholders = placeholders.map(|name| format!("{{{{{name}}}}}"));
    let steps = names("steps").into_iter().map(|path| match &*path {
        "done_when.artifacts" => path,
        _ => last(&path),
    });
    let steps: BTreeSet<String> = steps.chain(placeholders).collect();
    assert_eq!(code(row("| [Steps]")), steps);

    let on_page = code(row("| [Shipped pipelines]"));
    // The row also explains the halves of the names.
    let on_page: BTreeSet<String> = on_page
        .into_iter()
        .filter(|name| name.contains('-'))
        .collect();
    assert_eq!(on_page, names("pipelines").into_iter().collect());

    let (_, section) = page.split_once("\n### Commands\n").unwrap();
    let (section, _) = section.split_once("\n## ").unwrap();
    let mut on_page = BTreeSet::new();
    for line in section.lines().filter(|line| line.starts_with("| `")) {
        on_page.extend(code(line.split('|').nth(1).unwrap()));
        on_page.extend(code(line).into_iter().filter(|word| word.starts_with("--")));
    }
    let mut promised = BTreeSet::new();
    for file in all_names() {
        for (command, options) in file["commands"].as_object().into_iter().flatten() {
            promised.insert(command.clone());
            promised.extend(words(options));
        }
    }
    assert_eq!(on_page, promised);
}

/// Each event in the table of `wait` is either in a file with names or in the list of what can still change.
#[test]
fn every_event_is_promised_or_listed() {
    let page = read(&root().join("docs/OPERATING.md"));
    let (_, table) = page.split_once("\n| Event | Meaning |\n").unwrap();
    let rows = table.lines().take_while(|line| line.starts_with('|'));
    let cells = rows.map(|row| row.split('|').nth(1).unwrap());
    let on_page: BTreeSet<&str> = cells
        .flat_map(|cell| cell.split('`').skip(1).step_by(2))
        .collect();

    let listed = can_change("wait --json");
    let listed = listed.iter().filter_map(|line| {
        let event = line.strip_prefix("the event `")?;
        event.strip_suffix('`')
    });
    let promised = names("events");
    let mut known: Vec<&str> = promised.iter().map(String::as_str).chain(listed).collect();
    known.sort_unstable();
    // An event that is in both is there twice.
    let on_page: Vec<&str> = on_page.into_iter().collect();
    assert_eq!(
        known, on_page,
        "left: in a names*.json or in \"Output that can still change\" of docs/STABILITY.md, and only in one of them. \
         right: in the table of docs/OPERATING.md"
    );
}

/// No test compares these with what the commands print, so a merge could lose them without a sign.
#[test]
fn whole_outputs_stay_in_the_list() {
    for command in ["insights", "issues", "opened", "times --tokens"] {
        assert_eq!(can_change(command), ["all of its JSON"], "{command}");
    }
}

/// Everything else that has a name is in the tables of the pages that this one links to.
#[test]
fn the_pages_name_everything() {
    let text = pages();
    let code = in_backticks(&text);
    let mut wanted: BTreeSet<String> = BTreeSet::new();
    for key in ["events", "variables", "settings"] {
        wanted.extend(names(key));
    }
    for file in all_names() {
        for (_, keys) in file["output"].as_object().into_iter().flatten() {
            wanted.extend(keys.as_object().unwrap().keys().map(|path| last(path)));
        }
    }
    let missing: Vec<&String> = wanted
        .iter()
        .filter(|name| !code.contains(&***name))
        .collect();
    assert!(
        missing.is_empty(),
        "not in docs/STABILITY.md or a page that it links to: {missing:?}"
    );
}
