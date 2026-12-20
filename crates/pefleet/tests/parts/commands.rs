//! Commands that get wrong arguments, or a queue that cannot be read. `texts.rs` has what they print otherwise,
//! and the tests in `outside/` what they do.

use crate::common;

use common::{Stage, executable, outcome, put, read, repository, root, run, write};
use pefleet_kernel::problems::unknown_keys;
use serde_json::{Value, json};

fn ask(stage: &Stage, words: &[&str]) -> (Option<i32>, String) {
    let outcome = run(stage, "herdr", words, "");
    (outcome.code, outcome.out + &outcome.err)
}

const APPROVE_USAGE: &str =
    "usage: approve <id> [--tell TEXT | --prompt-file FILE] [--without-review | --whole-issue]";
const CONTINUE_USAGE: &str = "usage: continue <id> [extra instructions | --prompt-file FILE]";
const REJECT_USAGE: &str =
    "usage: reject <id> <feedback, or - to read standard input>|--prompt-file FILE [--to STEP]";

#[test]
fn mistakes_in_the_arguments_are_explained() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([{"id": "a", "prompt": "x", "status": "gate"}]),
    );
    let before = read(&stage.queue());
    for (words, why) in [
        (&["approve"][..], APPROVE_USAGE),
        (&["approve", "--tell", "x"], APPROVE_USAGE),
        (
            &["approve", "a", "--force"],
            &format!("unknown option: --force\n{APPROVE_USAGE}"),
        ),
        (
            &["approve", "a", "--tell", ""],
            "the text is empty, so nothing was approved",
        ),
        (&["rm", ""], "usage: rm <id> [--keep]"),
        (&["done"], "usage: done <id>"),
        (&["reset", "--force"], "usage: reset <id>"),
        (&["continue", "--force"], CONTINUE_USAGE),
        (&["reject", "--force", "x"], REJECT_USAGE),
        (&["clean", "--force"], "usage: clean [id...]"),
        (
            &["reject", "a", "x", "--to"],
            &format!("unknown option, or one without a value: --to\n{REJECT_USAGE}"),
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
        (
            &["reject", "a", "-"],
            "the feedback is empty: standard input",
        ),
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

fn goal(stage: &Stage, id: &str) -> Value {
    let queue: Value = serde_json::from_str(&read(&stage.queue())).unwrap();
    let mut goals = queue["goals"].as_array().unwrap().iter();
    goals.find(|goal| goal["id"] == id).unwrap().clone()
}

/// The prompt that a goal has in the queue
fn prompt(stage: &Stage, id: &str) -> Value {
    goal(stage, id)["prompt"].clone()
}

#[test]
fn a_prompt_comes_from_a_file_or_the_standard_input() {
    let stage = Stage::new();
    put(&stage, &json!([]));
    let brief = "# Don't \"guess\"\n\n$(x) `y`\n--first\n";
    let wanted = json!(brief.trim_end());
    write(&stage.dir.join("notes/brief.md"), brief);
    write(
        &stage.dir.join("marked.md"),
        &format!("\u{feff}{brief}\r\n"),
    );
    for (id, words, input) in [
        ("file", &["--prompt-file", "DIR/notes/brief.md"][..], "no"),
        ("marked", &["--prompt-file", "DIR/marked.md"], ""),
        ("input", &["--prompt-file", "-"], brief),
        // Without a prompt in between, the options can have any order.
        (
            "last",
            &["--ask-person", "--setup", "", "--prompt-file", "-"],
            brief,
        ),
    ] {
        let words = [&["add", id], words].concat();
        let outcome = run(&stage, "herdr", &words, input);
        assert_eq!(outcome.code, Some(0), "{words:?}: {}", outcome.err);
        assert_eq!(prompt(&stage, id), wanted, "{words:?}");
    }

    // The path starts where the person is, and not at the top of the repository.
    let mut command = stage.command(executable(), "herdr");
    let notes = stage.dir.join("notes");
    command.current_dir(&notes).env("PWD", &notes);
    command.args(["add", "here", "--prompt-file", "brief.md"]);
    let outcome = outcome(&stage, command, "");
    assert_eq!(outcome.code, Some(0), "{}", outcome.err);
    assert_eq!(prompt(&stage, "here"), wanted);

    assert_eq!(ask(&stage, &["add", "other", "x"]).0, Some(0));
    let change = ["change", "other", "--prompt-file", "DIR/notes/brief.md"];
    assert_eq!(ask(&stage, &change).0, Some(0));
    assert_eq!(prompt(&stage, "other"), wanted);
}

#[test]
fn feedback_comes_from_the_standard_input() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([{"id": "a", "prompt": "x", "status": "gate", "step": 1,
            "steps": [{"name": "one", "prompt": "x"}, {"name": "look", "type": "gate"}]}]),
    );
    let before = read(&stage.queue());
    assert_eq!(ask(&stage, &["reject", "a", ""]).0, Some(1));
    assert_eq!(read(&stage.queue()), before);
    let outcome = run(&stage, "herdr", &["reject", "a", "-"], "one\ntwo\n");
    assert_eq!(outcome.code, Some(0), "{}", outcome.err);
    assert_eq!(goal(&stage, "a")["feedback"][0]["text"], "one\ntwo");
}

#[test]
fn a_prompt_can_begin_like_the_option_for_a_file() {
    let stage = Stage::new();
    put(&stage, &json!([]));
    for (id, text) in [
        ("a", "--prompt-file is refused for a directory. Repair that"),
        ("b", "--prompt-file\nis refused"),
        ("c", "--prompt-file=x is refused"),
        ("d", "--force is missing in the help"),
        ("e", "--forcé"),
        ("f", "-1"),
    ] {
        assert_eq!(ask(&stage, &["add", id, text]).0, Some(0), "{text}");
        assert_eq!(prompt(&stage, id), text);
    }
}

#[test]
fn a_file_that_cannot_be_a_prompt_changes_nothing() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([
            {"id": "new", "prompt": "x", "status": "pending"},
            {"id": "stuck", "prompt": "x", "status": "park", "step": 0, "steps": [{"name": "one", "prompt": "x"}]},
        ]),
    );
    let before = read(&stage.queue());
    write(&stage.dir.join("good"), "x");
    write(&stage.dir.join("empty"), "");
    write(&stage.dir.join("blank"), " \n\n");
    write(&stage.dir.join("long"), &"x".repeat(100_001));
    std::fs::write(stage.dir.join("latin"), b"caf\xe9").unwrap();
    std::fs::write(stage.dir.join("utf-16"), b"a\0b\0").unwrap();
    for (command, what) in [
        (&["add", "b"][..], "prompt"),
        (&["adopt", "b", "--branch", "x"], "prompt"),
        (&["change", "new"], "prompt"),
        (&["reject", "stuck"], "feedback"),
        (&["continue", "stuck"], "text"),
        (&["approve", "stuck"], "text"),
    ] {
        for (file, why) in [
            (
                "DIR/gone",
                "cannot read the {}: DIR/gone: No such file or directory (os error 2)",
            ),
            ("DIR/empty", "the {} is empty: DIR/empty"),
            ("DIR/blank", "the {} is empty: DIR/blank"),
            (
                "DIR/long",
                "the {} is too long: DIR/long (100001 bytes, at most 100000). Keep the long part in a file, and let the text only name that file",
            ),
            ("-", "the {} is empty: standard input"),
            ("DIR/latin", "the {} is not text in UTF-8: DIR/latin"),
            ("DIR/utf-16", "the {} is not text in UTF-8: DIR/utf-16"),
            ("", "--prompt-file needs the name of a file"),
        ] {
            let words = [command, &["--prompt-file", file]].concat();
            let why = format!("pefleet: {}\n", why.replace("{}", what));
            assert_eq!(ask(&stage, &words), (Some(1), why), "{words:?}");
        }
    }
    let file = ["--prompt-file", "DIR/good"];
    let missing = "unknown option, or one without a value: --prompt-file";
    let unknown = |option: &str| format!("unknown option: {option}");
    let (nope, glued) = (unknown("--nope"), unknown("--prompt-file=DIR/good"));
    for (words, why) in [
        (
            [&["add", "b", "y"], &file[..]].concat(),
            "give the prompt in the command or with --prompt-file, not both",
        ),
        (
            [&["change", "new", "--prompt", "y"], &file[..]].concat(),
            "give the prompt in the command or with --prompt-file, not both",
        ),
        (
            [&["reject", "stuck", "-"], &file[..]].concat(),
            "give the feedback in the command or with --prompt-file, not both",
        ),
        (
            [&["continue", "stuck", "y"], &file[..]].concat(),
            "give the text in the command or with --prompt-file, not both",
        ),
        (
            [&["approve", "stuck", "--tell", "y"], &file[..]].concat(),
            "give the text in the command or with --prompt-file, not both",
        ),
        (
            [&["add", "b"], &file[..], &file[..]].concat(),
            "option given twice: --prompt-file",
        ),
        (
            vec!["add", "b", "-"],
            "to read the prompt from standard input, use --prompt-file -",
        ),
        (
            vec!["change", "new", "--prompt", "-"],
            "to read the prompt from standard input, use --prompt-file -",
        ),
        (
            vec!["continue", "stuck", "-"],
            "to read the text from standard input, use --prompt-file -",
        ),
        // Nobody has to wait for the standard input to hear of this.
        (vec!["add", "b", "--prompt-file", "-", "--nope"], &nope),
        // A single word like this is a mistake and no text.
        (vec!["add", "b", "--nope"], &nope),
        (vec!["reject", "stuck", "--nope"], &nope),
        (vec!["continue", "stuck", "--nope"], &nope),
        (vec!["add", "b", "-h"], "unknown option: -h"),
        (
            vec!["change", "new", "--prompt", "--nope"],
            "unknown option, or one without a value: --prompt",
        ),
        (
            vec!["approve", "stuck", "--tell", "--nope"],
            "unknown option, or one without a value: --tell",
        ),
        (
            vec!["approve", "stuck", "--tell", "-"],
            "to read the text from standard input, use --prompt-file -",
        ),
        (vec!["add", "b", "--prompt-file"], missing),
        (vec!["continue", "stuck", "--prompt-file"], missing),
        (vec!["add", "b", "--prompt-file=DIR/good"], &glued),
        (vec!["continue", "stuck", "--prompt-file=DIR/good"], &glued),
    ] {
        let mut why = format!("pefleet: {why}\n");
        let (code, said) = ask(&stage, &words);
        if why.contains("unknown option") {
            why += &format!("usage: {} <id> ", words[0]);
            assert!(said.starts_with(&why), "{words:?}: {said}");
        } else {
            assert_eq!(said, why, "{words:?}");
        }
        assert_eq!(code, Some(1), "{words:?}");
    }
    assert_eq!(read(&stage.queue()), before);
}

#[test]
fn a_text_without_quotes_is_refused_with_the_right_command() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([
            {"id": "new", "prompt": "x", "status": "pending"},
            {"id": "stuck", "prompt": "x", "status": "park", "step": 0, "steps": [{"name": "one", "prompt": "x"}]},
        ]),
    );
    let before = read(&stage.queue());
    for (words, what, right) in [
        ("continue stuck go on", "text", "continue stuck 'go on'"),
        (
            "continue stuck don't use --first",
            "text",
            r"continue stuck 'don'\''t use --first'",
        ),
        (
            "add b fix it --after new",
            "prompt",
            "add b 'fix it' --after new",
        ),
        (
            "adopt b fix it --branch x",
            "prompt",
            "adopt b 'fix it' --branch x",
        ),
        (
            "change new --first --prompt fix it --after new",
            "prompt",
            "change new --first --prompt 'fix it' --after new",
        ),
        (
            "reject stuck try again --to one",
            "feedback",
            "reject stuck 'try again' --to one",
        ),
        (
            "approve stuck --tell rename it",
            "text",
            "approve stuck --tell 'rename it'",
        ),
    ] {
        let words: Vec<&str> = words.split(' ').collect();
        let (code, said) = ask(&stage, &words);
        let start = format!("pefleet: the {what} has to be one argument, so put it in quotes");
        assert!(said.starts_with(&start), "{words:?}: {said}");
        // An option may be a word of the text, and the command would cut it off.
        let warns = said.contains("if the words from the first -- on belong to it");
        let may_cut = !["continue", "approve"].contains(&words[0]);
        assert_eq!(warns, may_cut, "{said}");
        assert!(said.ends_with(&format!("pefleet {right}\n")), "{said}");
        assert_eq!(code, Some(1), "{words:?}");
    }
    // As from `$(cat FILE)`
    let words = [&["add", "b"], &["word"; 200][..]].concat();
    let why = "pefleet: the prompt has to be one argument, so put it in quotes, as in \"$(cat FILE)\", or use --prompt-file FILE\n";
    assert_eq!(ask(&stage, &words), (Some(1), why.into()));
    assert_eq!(read(&stage.queue()), before);
}

/// `approve a but rename it first` is no approval.
#[test]
fn words_that_a_command_would_ignore_are_refused() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([
            {"id": "a", "prompt": "x", "status": "gate", "steps": [{"name": "look", "type": "gate"}, {"name": "land", "prompt": "x"}]},
            {"id": "end", "prompt": "x", "status": "gate", "steps": [{"name": "look", "type": "gate"}]},
            {"id": "b", "prompt": "x", "status": "park", "check_run": {"phase": "running", "run": "r", "token": "t"}, "token": "t"},
        ]),
    );
    let before = read(&stage.queue());
    let notes = stage.home().join("goals/gone/notes.md");
    write(&notes, "x");
    for (words, right) in [
        (
            "approve a but rename it",
            Some(
                "reject a 'but rename it'. To approve, and tell the worker this for its next step: PEFLEET_SANDBOX=DIR PEFLEET_HOME=DIR/home pefleet approve a --tell 'but rename it'",
            ),
        ),
        (
            "approve a b",
            Some(
                "reject a b. To approve, and tell the worker this for its next step: PEFLEET_SANDBOX=DIR PEFLEET_HOME=DIR/home pefleet approve a --tell b",
            ),
        ),
        // Nobody would get the text then.
        ("approve end a", Some("reject end a")),
        ("approve b use it", Some("continue b 'use it'")),
        ("accept b use it", Some("continue b 'use it'")),
        ("done a but rename it", Some("reject a 'but rename it'")),
        ("reset b use it", Some("continue b 'use it'")),
        ("approve nobody x", None),
        ("rm a b", None),
        ("rm gone a", None),
        ("rm a --keep b", None),
    ] {
        let words: Vec<&str> = words.split(' ').collect();
        let (code, said) = ask(&stage, &words);
        let (only, options) = match words[0] {
            "approve" => (
                " but its options",
                " [--tell TEXT | --prompt-file FILE] [--without-review | --whole-issue]",
            ),
            "rm" => (" but its options", " [--keep]"),
            _ => ("", ""),
        };
        let start = format!(
            "pefleet: {} takes the ID of one goal and nothing else{only}, so nothing was done. Several goals need a command each",
            words[0]
        );
        assert!(said.starts_with(&start), "{words:?}: {said}");
        let end = match right {
            Some(right) => format!(" pefleet {right}"),
            None => "need a command each".into(),
        };
        let end = format!("{end}\nusage: {} <id>{options}\n", words[0]);
        assert!(said.ends_with(&end), "{words:?}: {said}");
        assert_eq!(code, Some(1), "{words:?}");
        assert_eq!(read(&stage.queue()), before, "{words:?}");
    }
    assert!(notes.exists());
    // Nobody has said anything with an empty one, as from `"$REMARK"`.
    assert_eq!(ask(&stage, &["approve", "a", ""]).0, Some(0));
}

/// Somebody types the text for a gate, and another person opens that one meanwhile. The next gate stays shut.
#[test]
fn an_approval_is_for_the_gate_from_before_its_text_was_typed() {
    let stage = Stage::new();
    let gate = |name: &str| json!({"name": name, "type": "gate"});
    let steps = json!([gate("first"), gate("second"), {"name": "land", "prompt": "x"}]);
    put(
        &stage,
        &json!([{"id": "a", "prompt": "x", "status": "gate", "gate_since": 5, "steps": steps}]),
    );
    let typed = stage.dir.join("typed");
    let made = std::process::Command::new("mkfifo").arg(&typed).status();
    assert!(made.unwrap().success());
    let (code, said) = std::thread::scope(|scope| {
        let slow = scope.spawn(|| ask(&stage, &["approve", "a", "--prompt-file", "DIR/typed"]));
        // This waits until the other one reads.
        let mut typing = std::fs::OpenOptions::new()
            .write(true)
            .open(&typed)
            .unwrap();
        assert_eq!(ask(&stage, &["approve", "a"]).0, Some(0));
        std::io::Write::write_all(&mut typing, b"rename it").unwrap();
        drop(typing);
        slow.join().unwrap()
    });
    assert_eq!(code, Some(1), "{said}");
    let queue = read(&stage.queue());
    assert_eq!(queue.matches("\"approvals\"").count(), 1, "{queue}");
    assert!(!queue.contains("rename it"), "{queue}");
    assert!(said.contains("changed"), "{said}");
}

/// `stop a` would stop the daemon, and `init --help` would create a queue.
#[test]
fn commands_without_arguments_refuse_all_words() {
    let stage = Stage::new();
    let init = |word: &str| ask(&stage, &["init", word]);
    let refusal = |command: &str| {
        let why = "takes no arguments, so nothing was done";
        (
            Some(1),
            format!("pefleet: {command} {why}\nusage: {command}\n"),
        )
    };
    assert_eq!(init("--help"), refusal("init"));
    assert!(!stage.queue().exists());

    // Without goals, so that `run` would end
    put(&stage, &json!([]));
    for command in [
        "list",
        "ls",
        "check",
        "doctor",
        "next",
        "gates",
        "start",
        "stop",
        "tick",
        "run",
        "help",
        "--version",
    ] {
        // An empty word is what `"$ID"` gives without an ID.
        for words in [&["--nope"][..], &[""], &["a", "b"]] {
            let words = [&[command], words].concat();
            assert_eq!(ask(&stage, &words), refusal(command), "{words:?}");
        }
    }
    assert!(!stage.home().join("pefleet.log").exists());
}

#[test]
fn clean_looks_at_all_words_first() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([{"id": "a", "prompt": "x", "status": "done"}]),
    );
    let refused = (Some(1), "pefleet: usage: clean [id...]\n".to_string());
    assert_eq!(ask(&stage, &["clean", "a", "--force"]), refused);
    assert_eq!(ask(&stage, &["clean", "a --force"]), refused);
}

/// Nothing else repairs a queue that somebody has written by hand.
#[test]
fn a_goal_with_an_odd_id_can_be_removed() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([{"id": "-x", "prompt": "x", "status": "pending"}]),
    );
    let refused = (Some(1), "pefleet: usage: rm <id> [--keep]\n".to_string());
    assert_eq!(ask(&stage, &["rm", "-y"]), refused);
    assert_eq!(ask(&stage, &["rm", "-x"]).0, Some(0));
}

#[test]
fn a_text_in_the_command_has_the_same_limit_as_one_from_a_file() {
    let stage = Stage::new();
    put(&stage, &json!([]));
    let long = "x".repeat(100_001);
    let why = "pefleet: the prompt is too long (100001 bytes, at most 100000). Keep the long part in a file, and let the text only name that file\n";
    assert_eq!(ask(&stage, &["add", "a", &long]), (Some(1), why.into()));
    assert_eq!(ask(&stage, &["add", "a", &long[1..]]).0, Some(0));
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
    for text in [
        "{",
        "",
        r#"{"goals": 5}"#,
        r#"{"version": 2, "goals": [{"id": "a", "prompt": "x", "status": "gate"}]}"#,
    ] {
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
    // No round could do anything, and each would call a person again.
    for command in ["tick", "run", "start", "tidy"] {
        assert_eq!(ask(&stage, &[command]), (Some(1), why.into()), "{command}");
    }
}

const UNKNOWN: &str = "Such a key is misspelled, or needs a newer pefleet. If it is your own, such as a comment, take it out. Change it in";

#[test]
fn a_key_that_no_step_has_is_refused() {
    let stage = Stage::new();
    put(&stage, &json!([{"id": "a", "prompt": "x"}]));
    let before = read(&stage.queue());
    let steps = r#"[{"name": "one", "prompt": "x", "chekcs": ["tests"]}, {"name": "look", "type": "gate", "why": "x"}]"#;
    write(&stage.dir.join("steps.json"), steps);
    write(&stage.home().join("pipelines/mine.json"), steps);
    for (words, file) in [
        (
            &["add", "b", "x", "--steps-file", "DIR/steps.json"][..],
            "DIR/steps.json",
        ),
        (
            &["add", "b", "x", "--pipeline", "mine"],
            "DIR/home/pipelines/mine.json",
        ),
        (
            &["adopt", "b", "x", "--pipeline", "mine", "--at", "one"],
            "DIR/home/pipelines/mine.json",
        ),
        (
            &["change", "a", "--pipeline", "mine"],
            "DIR/home/pipelines/mine.json",
        ),
    ] {
        let expected = format!(
            "{file}: step one: unknown key \"chekcs\"\n{file}: step look: unknown key \"why\"\n{UNKNOWN} the file\n"
        );
        assert_eq!(ask(&stage, words), (Some(1), expected), "{words:?}");
    }
    assert_eq!(read(&stage.queue()), before);
}

/// A new key has to be in the list of the kernel, or nobody can use it.
#[test]
fn the_steps_that_come_with_pefleet_have_only_known_keys() {
    let files = std::fs::read_dir(root().join("pipelines")).unwrap();
    let mut all: Vec<Value> = files
        .map(|file| serde_json::from_str(&read(&file.unwrap().path())).unwrap())
        .collect();
    assert!(all.len() >= 4);
    let sample = read(&root().join("examples/queue.sample.json"));
    let sample: Value = serde_json::from_str(&sample).unwrap();
    let goals = sample["goals"].as_array().unwrap();
    all.extend(goals.iter().map(|goal| goal["steps"].clone()));
    for steps in all {
        assert_eq!(unknown_keys(&steps), [""; 0], "{steps}");
    }
}

#[test]
fn the_pipelines_that_come_with_pefleet_can_be_used() {
    let stage = Stage::new();
    repository(&stage.dir);
    put(&stage, &json!([]));
    let mut count = 0;
    for file in std::fs::read_dir(root().join("pipelines")).unwrap() {
        let file = file.unwrap().path();
        if file.extension().is_none_or(|kind| kind != "json") {
            continue;
        }
        let name = file.file_stem().unwrap().to_str().unwrap();
        let (code, said) = ask(&stage, &["add", name, "x", "--pipeline", name]);
        assert_eq!(code, Some(0), "{name}: {said}");
        let steps: Value = serde_json::from_str(&read(&file)).unwrap();
        assert_eq!(goal(&stage, name)["steps"], steps, "{name}");
        count += 1;
    }
    assert!(count >= 4);
    let (code, said) = ask(&stage, &["check"]);
    assert_eq!(code, Some(0), "{said}");

    // Those of full-pr are in a test in `outside/gates.rs`.
    let quick = goal(&stage, "quick-pr")["steps"].clone();
    let last = quick.as_array().unwrap().last().unwrap();
    assert_eq!(last["name"], "await-review");
    assert_eq!(
        last["watch"],
        json!(["github/conflicts", "github/ci", "github/unpushed"])
    );
    assert_eq!(last["watch_checks"], json!(["github/pr"]));
}

#[test]
fn a_byte_order_mark_is_ignored() {
    let stage = Stage::new();
    write(&stage.queue(), "\u{feff}{\"goals\": []}");
    assert_eq!(
        ask(&stage, &["check"]),
        (Some(0), "OK: DIR/home\nSANDBOX DIR\n".into())
    );
}

/// So that a person sees that the name is right
#[test]
fn check_names_the_notes_for_whoever_looks_after_the_queue() {
    let stage = Stage::new();
    put(&stage, &json!([]));
    let notes = stage.home().join("orchestrator.md");
    std::fs::create_dir(&notes).unwrap();
    let without = "OK: DIR/home\nSANDBOX DIR\n";
    assert_eq!(ask(&stage, &["check"]), (Some(0), without.into()));
    std::fs::remove_dir(&notes).unwrap();
    write(&notes, "Ask before noon.\n");
    let with =
        format!("{without}Notes for whoever looks after this queue: DIR/home/orchestrator.md\n");
    assert_eq!(ask(&stage, &["check"]), (Some(0), with));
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

/// Otherwise the goal would start from a base `--first`, and not be put first.
#[test]
fn an_option_is_no_value_of_the_one_before_it() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([
            {"id": "new", "prompt": "x", "status": "pending"},
            {"id": "gate", "prompt": "x", "status": "gate"},
        ]),
    );
    let before = read(&stage.queue());
    for (words, option) in [
        ("add b x --base --first", "--base"),
        ("add b x --setup --ask-person", "--setup"),
        ("add b x --after --base main", "--after"),
        ("add b --prompt-file --first", "--prompt-file"),
        ("add b x --ahead-of --ask-person", "--ahead-of"),
        ("adopt b x --branch --at one", "--branch"),
        ("change new --prompt --first", "--prompt"),
        ("reject gate x --to --prompt-file", "--to"),
        ("wait --timeout-min --json", "--timeout-min"),
    ] {
        let words: Vec<&str> = words.split(' ').collect();
        let (code, said) = ask(&stage, &words);
        let why = format!("pefleet: unknown option, or one without a value: {option}\n");
        assert!(said.starts_with(&why), "{words:?}: {said}");
        assert_eq!(code, Some(1), "{words:?}");
    }
    assert_eq!(read(&stage.queue()), before);

    // These are for the agent, and begin like this.
    let words = ["add", "b", "x", "--agent-args", "--verbose", "--first"];
    assert_eq!(ask(&stage, &words).0, Some(0));
    let queue: Value = serde_json::from_str(&read(&stage.queue())).unwrap();
    assert_eq!(queue["goals"][0]["agent_args"], "--verbose");
}

/// A pipeline can come from somebody else, and nobody has looked at the names in it yet.
#[test]
fn what_is_in_a_pipeline_cannot_change_what_the_terminal_shows() {
    let stage = Stage::new();
    put(&stage, &json!([]));
    let file = stage.dir.join("steps.json");
    let name = "one\u{1b}[8m\nAdded b";
    for (steps, why) in [
        (
            json!([{"name": name, "prompt": "x"}]),
            "b: malformed step name: one\\u{1b}[8m\\nAdded b\n",
        ),
        (
            json!([{"name": name, "prompt": "x", "chekcs": []}]),
            "DIR/steps.json: step one\\u{1b}[8m\\nAdded b: unknown key \"chekcs\"\n",
        ),
        (
            json!(["\u{9b}8m"]),
            "pefleet: cannot read queue.json: cannot read name of \"\\u{9b}8m\"\n",
        ),
        (
            json!([{"name": "one", "prompt_file": name}]),
            "b: no such file in prompts: one\\u{1b}[8m\\nAdded b (looked in ",
        ),
    ] {
        write(&file, &steps.to_string());
        let (code, said) = ask(&stage, &["add", "b", "x", "--steps-file", "DIR/steps.json"]);
        assert!(said.starts_with(why), "{said:?}");
        assert_eq!(code, Some(1));
    }
}
