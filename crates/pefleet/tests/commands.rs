//! Commands that get wrong arguments, or a queue that cannot be read. `texts.rs` has what they print otherwise,
//! and `tests/run.sh` what they do.

mod common;

use common::{Stage, executable, outcome, put, read, run, write};
use serde_json::{Value, json};

fn ask(stage: &Stage, words: &[&str]) -> (Option<i32>, String) {
    let outcome = run(stage, "herdr", words, "");
    (outcome.code, outcome.out + &outcome.err)
}

#[test]
fn mistakes_in_the_arguments_are_explained() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([{"id": "a", "prompt": "x", "status": "gate"}]),
    );
    let before = read(&stage.queue());
    for (words, why) in [
        (&["approve"][..], "usage: approve <id>"),
        (&["rm", ""], "usage: rm <id>"),
        (&["done"], "an ID is required"),
        (
            &["add", "b", "x", "--after"],
            "unknown option, or one without a value: --after",
        ),
        (
            &["reject", "a", "x", "--to"],
            "unknown option, or one without a value: --to",
        ),
        (
            &["add", "b", "x", "--timeout-min", "soon"],
            "cannot parse the arguments",
        ),
        // Decided with the kernel: a limit that nobody can calculate with does not get into the queue.
        (
            &["add", "b", "x", "--timeout-min", "\"soon\""],
            "cannot read queue.json: b: timeout_min: not a number",
        ),
        (&["reject", "a", "-"], "the feedback is empty"),
        (
            &["opened", "--since", "yesterday"],
            "usage: opened [--since 12h|2d|\"YYYY-MM-DD HH:MM\"] [--json]",
        ),
        (
            &["opened", "--since", "1d", "--since", "2d"],
            "option given twice: --since",
        ),
        (
            &["add", "b", "x", "--base", "main", "--base", "next"],
            "option given twice: --base",
        ),
        (
            &["add", "b", "x", "--setup", "", "--setup", "make"],
            "option given twice: --setup",
        ),
        (
            &[
                "add",
                "b",
                "x",
                "--pipeline",
                "full-pr",
                "--pipeline",
                "quick-pr",
            ],
            "option given twice: --pipeline",
        ),
        (
            &["reject", "a", "x", "--to", "one", "--to", "two"],
            "option given twice: --to",
        ),
    ] {
        assert_eq!(ask(&stage, words), (Some(1), format!("pefleet: {why}\n")));
    }
    assert_eq!(read(&stage.queue()), before);
}

#[test]
fn lists_add_up_when_their_option_is_repeated() {
    let stage = Stage::new();
    let goal = |id: &str| json!({"id": id, "prompt": "x", "status": "pending"});
    put(&stage, &json!([goal("a"), goal("b"), goal("c")]));
    let words = [
        "add",
        "d",
        "x",
        "--after",
        "a,b",
        "--resources",
        "db",
        "--after",
        "c",
        "--resources",
        "api,x",
    ];
    assert_eq!(ask(&stage, &words).0, Some(0));
    let queue: Value = serde_json::from_str(&read(&stage.queue())).unwrap();
    let added = &queue["goals"][3];
    assert_eq!(added["after"], json!(["a", "b", "c"]));
    assert_eq!(added["resources"], json!(["db", "api", "x"]));
}

#[test]
fn a_queue_that_cannot_be_read_stops_every_command() {
    let stage = Stage::new();
    for text in ["{", "", r#"{"goals": 5}"#] {
        write(&stage.queue(), text);
        for words in [
            &["list"][..],
            &["check"],
            &["next"],
            &["gates"],
            &["times"],
            &["opened"],
            &["wait"],
            &["add", "a", "x"],
            &["approve", "a"],
            &["reject", "a", "x"],
            &["done", "a"],
            &["rm", "a"],
            &["continue", "a"],
            &["accept", "a"],
            &["clean"],
            &["tick"],
            &["run"],
            &["start"],
        ] {
            let (code, said) = ask(&stage, words);
            assert_eq!(code, Some(1), "{words:?}");
            assert!(
                said.starts_with("pefleet: cannot read queue.json: "),
                "{words:?}: {said}"
            );
        }
        assert_eq!(read(&stage.queue()), text);
    }
    assert!(!stage.home().join("queue.json.lock").exists());
}

#[test]
fn add_fails_if_the_queue_cannot_be_written() {
    let stage = Stage::new();
    put(&stage, &json!([]));
    let before = read(&stage.queue());
    // The queue is written to a file beside it first, named after the process. Let this one lead nowhere.
    let mut command = stage.command("bash", "herdr");
    command.args([
        "-c",
        "ln -s no/such/place \"$1.tmp.$$\"; exec \"$0\" add a x",
    ]);
    command.arg(executable()).arg(stage.queue());
    let outcome = outcome(&stage, command, "");
    assert_eq!((outcome.code, outcome.out.as_str()), (Some(1), ""));
    let why = "pefleet: cannot write the queue: ";
    assert!(outcome.err.starts_with(why), "{}", outcome.err);
    assert_eq!(read(&stage.queue()), before);
}

#[test]
fn a_reader_that_goes_away_does_no_harm() {
    let stage = Stage::new();
    put(&stage, &json!([]));
    let mut command = stage.command("bash", "herdr");
    command.args(["-c", "\"$0\" help | true; echo ${PIPESTATUS[0]}"]);
    command.arg(executable());
    let outcome = outcome(&stage, command, "");
    assert_eq!((outcome.out, outcome.err), ("0\n".into(), String::new()));
}

#[test]
fn a_goal_with_an_odd_id_does_not_lead_out_of_its_directory() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([{"id": "..", "prompt": "x", "status": "done"}]),
    );
    write(&stage.home().join("goals/a/design.md"), "x");
    assert_eq!(ask(&stage, &["rm", ".."]).0, Some(0));
    assert!(stage.home().join("goals/a/design.md").exists());
    assert!(stage.queue().exists());
}

#[test]
fn check_reports_what_stops_the_other_commands() {
    let stage = Stage::new();
    let goals = json!([
        {"id": "a", "prompt": "x", "status": "gate"}, {"id": "b", "prompt": "x", "timeout_min": "1h"}
    ]);
    put(&stage, &goals);
    let why = "pefleet: cannot read queue.json: b: timeout_min: not a number\n";
    assert_eq!(ask(&stage, &["check"]), (Some(1), why.into()));
    assert_eq!(ask(&stage, &["approve", "a"]), (Some(1), why.into()));
}

#[test]
fn a_byte_order_mark_is_ignored() {
    let stage = Stage::new();
    write(&stage.queue(), "\u{feff}{\"goals\": []}");
    assert_eq!(ask(&stage, &["check"]), (Some(0), "OK: DIR/home\n".into()));
}

/// Whoever reads that nothing has opened does not look any further.
#[test]
fn opened_does_not_pass_over_what_it_cannot_read() {
    let stage = Stage::new();
    let goal = |approvals: Value| json!([{"id": "a", "prompt": "x", "status": "done", "approvals": approvals}]);
    for (queue, why) in [
        (
            json!({"goals": [], "opened": {"a": []}}),
            "opened: not an array",
        ),
        (
            json!({"goals": [], "opened": [null]}),
            "opened: not an object",
        ),
        (
            json!({"goals": [], "opened": [{"at": "noon"}]}),
            "opened: at: not a number",
        ),
        (
            json!({"goals": goal(json!("?"))}),
            "a: approvals: not an array",
        ),
        (
            json!({"goals": goal(json!([{"via": "conditions", "at": "noon"}]))}),
            "a: approvals: at: not a number",
        ),
    ] {
        write(&stage.queue(), &queue.to_string());
        let said = format!("pefleet: cannot read queue.json: {why}\n");
        assert_eq!(ask(&stage, &["opened"]), (Some(1), said));
    }
}
