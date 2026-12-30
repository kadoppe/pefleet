//! `review/crit`, with `tests/fake-crit` in place of crit. Whoever ends the review, the server of crit must not stay behind,
//! or the next review could find its port taken.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::scene::{Goal, Said, root};

const CRIT: &str = "review/crit";
/// What the stand-in says
const ADDRESS: &str = "http://localhost:50195";
const NO_STORY: &str =
    "The worker has written no story about exactly these commits, so crit gets none.";

/// The goal at a gate, and a person who reviews its change in crit
fn goal() -> Goal {
    let mut goal = Goal::new();
    let bin = goal.path("crit");
    fs::create_dir(&bin).unwrap();
    symlink(root().join("tests/fake-crit"), bin.join("crit")).unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    let tip = goal.tip("pefleet/a");
    let address = goal.path("address").display().to_string();
    goal.set = vec![
        ("HOME", goal.path("home").display().to_string()),
        ("XDG_STATE_HOME", goal.path("xdg").display().to_string()),
        ("PATH", format!("{}:{path}", bin.display())),
        ("PEFLEET_SHOW_FROM", goal.base().to_string()),
        ("PEFLEET_SHOW_TO", tip),
        ("PEFLEET_SHOW_FILES", String::new()),
        ("PEFLEET_SHOW_ADDRESS", address),
    ];
    goal
}

fn set(goal: &mut Goal, name: &'static str, value: &str) {
    goal.set.retain(|(known, _)| *known != name);
    goal.set.push((name, value.into()));
}

fn program(path: &Path, script: &str) {
    fs::write(path, format!("#!/bin/bash\n{script}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// crit is this script from now on. It can call the stand-in as "$CRIT".
fn crit_is(goal: &Goal, script: &str) {
    let crit = goal.path("crit/crit");
    fs::remove_file(&crit).unwrap();
    let real = root().join("tests/fake-crit");
    program(&crit, &format!("CRIT='{}'\n{script}", real.display()));
}

/// The open comments in crit
fn comments(goal: &Goal, comments: &Value) {
    fs::write(goal.stub("crit-comments.json"), comments.to_string()).unwrap();
}

/// What the person does in crit. The last line that this script prints says how the review ends, as `tests/fake-crit` says.
fn person(goal: &Goal, script: &str) {
    program(&goal.stub("crit-person"), script);
}

/// A review to its end, which the person brings about as `script` says
fn review(goal: &Goal, script: &str) -> Said {
    person(goal, script);
    let _ = fs::remove_file(goal.path("address"));
    goal.run(CRIT)
}

/// It ended with this code, and has said this on the standard error, where crit's own words are too
#[track_caller]
fn ends(said: Said, code: i32, err: &str) -> Said {
    assert_eq!(said.code, Some(code), "{}{}", said.out, said.err);
    assert!(said.err.contains(err), "no {err:?} in: {}", said.err);
    said
}

/// It has no result, and says why
#[track_caller]
fn no_result(said: Said, why: &str) -> Said {
    let said = ends(said, 1, why);
    assert_eq!(said.out, "");
    said
}

/// The person has finished, and has no comments.
#[track_caller]
fn nothing(said: Said) -> Said {
    let said = ends(said, 0, "");
    assert_eq!(said.out, "");
    said
}

/// The server that crit has started last, as the stand-in says
fn server(goal: &Goal) -> String {
    let pid = fs::read_to_string(goal.stub("crit-server")).unwrap_or_default();
    pid.trim().into()
}

fn runs(pid: &str) -> bool {
    let mut kill = Command::new("kill");
    kill.args(["-0", pid]).stderr(Stdio::null());
    !pid.is_empty() && kill.status().unwrap().success()
}

fn signal(pid: &str, signal: &str) {
    let sent = Command::new("kill")
        .args([&format!("-{signal}"), "--", pid])
        .status();
    assert!(sent.unwrap().success(), "kill -{signal} {pid}");
}

fn within(seconds: u64, done: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(seconds);
    while !done() {
        if Instant::now() > end {
            return false;
        }
        thread::sleep(Duration::from_millis(100));
    }
    true
}

/// No server of crit is left.
#[track_caller]
fn has_ended(goal: &Goal) {
    let pid = server(goal);
    assert!(
        within(5, || !runs(&pid)),
        "the server {pid} of crit still runs"
    );
}

/// The calls of crit until now
fn calls(goal: &Goal) -> String {
    fs::read_to_string(goal.stub("crit-calls.log")).unwrap_or_default()
}

/// Start a review that runs until it is told to end, and wait until it has an address.
fn started(goal: &Goal) -> std::process::Child {
    let _ = fs::remove_file(goal.path("address"));
    let review = goal.start(CRIT);
    let has_address = || fs::metadata(goal.path("address")).is_ok_and(|file| file.len() > 0);
    assert!(within(10, has_address), "there is no address");
    review
}

#[test]
fn review_in_crit() {
    let goal = goal();
    let said = nothing(review(&goal, "echo finish"));
    assert!(said.err.contains("approved: true"), "{}", said.err);
    let address = fs::read_to_string(goal.path("address")).unwrap();
    assert_eq!(address, format!("{ADDRESS}\n"), "the address");
    has_ended(&goal);
    let tree = goal.worktree().display().to_string();
    let call = format!(
        "{tree}: --no-ignore --range {}..{}",
        goal.base(),
        goal.tip("pefleet/a")
    );
    assert!(calls(&goal).contains(&call), "{}", calls(&goal));

    let commit = goal.tip("pefleet/a");
    comments(
        &goal,
        &json!([
            {"scope": "review", "start_line": 0, "end_line": 0, "body": "Mostly fine", "head_sha": commit},
            {"scope": "file", "path": "my notes.txt", "start_line": 0, "end_line": 0, "body": "Needed?", "head_sha": commit},
            {"scope": "line", "path": "one.txt", "start_line": 2, "end_line": 4, "head_sha": commit,
             "body": "Too long.\r\nSplit it", "replies": [{"author": "b", "body": "I agree"}]},
            {"scope": "line", "path": "one.txt", "start_line": 7, "end_line": 7, "side": "old", "quote": "old name",
             "body": "Why?", "head_sha": "3f2a"},
        ]),
    );
    let said = ends(review(&goal, "echo finish"), 10, "approved: false");
    assert_eq!(
        said.out,
        "- In general: Mostly fine
- my notes.txt: Needed?
- one.txt:2-4: Too long.
  Split it
  Reply: I agree
- one.txt:7 (in the old version) (in commit 3f2a): about \"old name\": Why?
"
    );
    has_ended(&goal);
    // These have comments too, but nobody has finished the review.
    let said = review(&goal, "echo stop");
    no_result(said, "crit was stopped before you finished the review");
    has_ended(&goal);
    no_result(
        review(&goal, "echo leave"),
        "crit has ended without a decision",
    );
    has_ended(&goal);
    // Without the line that names the session, comments could not be found.
    fs::write(goal.stub("crit-config.json"), r#"{"quiet": true}"#).unwrap();
    no_result(review(&goal, "echo finish"), "has \"quiet\"");
    let last = calls(&goal).lines().last().map(str::to_string);
    assert!(last.unwrap().ends_with(": config"), "{}", calls(&goal));
}

#[test]
fn review_in_crit_of_files() {
    let mut goal = goal();
    let design = goal.state("my design.md");
    fs::write(&design, "plan\n").unwrap();
    let other = goal.state("other.md");
    fs::write(&other, "more\n").unwrap();
    let (design, other) = (design.display().to_string(), other.display().to_string());
    set(&mut goal, "PEFLEET_SHOW_FROM", "");
    set(&mut goal, "PEFLEET_SHOW_TO", "");
    set(
        &mut goal,
        "PEFLEET_SHOW_FILES",
        &format!("{design}\n{other}"),
    );
    let comment =
        json!({"scope": "line", "path": design, "start_line": 1, "end_line": 1, "body": "Which?"});
    comments(&goal, &json!([comment]));
    let said = ends(review(&goal, "echo finish"), 10, "");
    assert_eq!(said.out, format!("- {design}:1: Which?\n"));
    let call = format!("--no-ignore {design} {other}\n");
    assert!(calls(&goal).contains(&call), "{}", calls(&goal));
    has_ended(&goal);
}

#[test]
fn review_in_crit_that_nobody_needs_any_more() {
    let goal = goal();
    nothing(review(&goal, "echo finish"));
    has_ended(&goal);
    person(&goal, "exec sleep 30");
    let review = started(&goal);
    signal(&review.id().to_string(), "TERM");
    no_result(Said::of_child(review), "ended before you finished");
    has_ended(&goal);
}

/// Somebody ends the review by hand, or the terminal of `pefleet review` closes. pefleet itself tells the whole group.
#[test]
fn review_in_crit_ends_its_server_whatever_signal_ends_it() {
    let goal = goal();
    person(&goal, "exec sleep 30");
    for (name, group) in [("INT", false), ("HUP", false), ("TERM", true)] {
        let review = started(&goal);
        assert!(runs(&server(&goal)), "{name}");
        let pid = review.id().to_string();
        let begin = Instant::now();
        signal(&if group { format!("-{pid}") } else { pid }, name);
        no_result(Said::of_child(review), "ended before you finished");
        has_ended(&goal);
        // pefleet kills everything after 5 seconds.
        assert!(begin.elapsed() < Duration::from_secs(5), "{name}");
    }
}

/// crit itself fails to end the server that it has started.
#[test]
fn review_in_crit_ends_a_server_that_crit_leaves_behind() {
    let goal = goal();
    // crit is killed.
    no_result(
        review(&goal, "kill -KILL $PPID"),
        "crit has ended without a decision",
    );
    has_ended(&goal);
    // crit cannot say which comments are open.
    comments(&goal, &json!([{"scope": "review", "body": "Mostly fine"}]));
    crit_is(
        &goal,
        "[ \"$1\" != comments ] || { echo broken >&2; exit 1; }\nexec \"$CRIT\" \"$@\"",
    );
    let said = review(&goal, "echo finish");
    no_result(said, "crit was stopped before you finished the review");
    has_ended(&goal);

    // crit does not end when it is told to. Its server does, and pefleet would kill everything after 5 seconds.
    crit_is(
        &goal,
        "[ \"$1\" = --no-ignore ] || exec \"$CRIT\" \"$@\"\n\"$CRIT\" \"$@\" & trap '' TERM\nwait $!",
    );
    person(&goal, "echo $$ > \"$STUB/person\"; exec sleep 30");
    let review = started(&goal);
    let begin = Instant::now();
    signal(&review.id().to_string(), "TERM");
    let said = Said::of_child(review);
    let took = begin.elapsed();
    let person = fs::read_to_string(goal.stub("person")).unwrap();
    signal(person.trim(), "KILL");
    no_result(said, "ended before you finished");
    assert!(!runs(&server(&goal)), "the server of crit still runs");
    assert!(took < Duration::from_secs(5), "it took {took:?}");
}

/// The review used a server that was there before. Somebody else may use it.
#[test]
fn review_in_crit_leaves_a_server_alone_that_ran_before() {
    let goal = goal();
    // In a group of its own, as a server of crit is. A process that has ended is still there until the test has reaped it.
    let mut before = Command::new("sleep")
        .arg("60")
        .process_group(0)
        .spawn()
        .unwrap();
    let pid = before.id().to_string();
    fs::write(goal.stub("crit-server"), &pid).unwrap();
    let tip = goal.tip("pefleet/a");
    comments(
        &goal,
        &json!([{"scope": "review", "body": "Mostly fine", "head_sha": tip}]),
    );
    let said = ends(review(&goal, "echo finish"), 10, "");
    assert!(
        said.err.contains("Connected to crit daemon at"),
        "{}",
        said.err
    );
    assert!(
        said.err
            .contains("The server of crit ran before, so it was left running.")
    );
    assert_eq!(said.out, "- In general: Mostly fine\n");
    person(&goal, "exec sleep 30");
    let review = started(&goal);
    signal(&review.id().to_string(), "TERM");
    no_result(Said::of_child(review), "ended before you finished");
    thread::sleep(Duration::from_millis(300));
    let still = before.try_wait().unwrap().is_none();
    let _ = before.kill();
    before.wait().unwrap();
    assert!(still, "the server that ran before was ended");
}

/// crit says nothing about a review because it cannot open one.
#[test]
fn review_in_crit_that_crit_cannot_open() {
    let mut goal = goal();
    set(&mut goal, "PEFLEET_SHOW_TO", &"0".repeat(40));
    let said = no_result(
        review(&goal, "echo finish"),
        "crit has ended without a decision",
    );
    assert!(said.err.contains("not present locally"), "{}", said.err);
    assert!(!goal.path("address").exists());
}

#[test]
fn review_in_crit_reads_its_configuration() {
    let goal = goal();
    for (config, quiet) in [
        ("not json", false),
        (r#"{"quiet": false}"#, false),
        (r#"{"quiet": "true"}"#, true),
        (r#"{"host": "127.0.0.1"}"#, false),
    ] {
        fs::write(goal.stub("crit-config.json"), config).unwrap();
        let said = review(&goal, "echo finish");
        match quiet {
            true => no_result(said, "pefleet needs it switched off"),
            false => nothing(said),
        };
    }
    // crit has no configuration to give.
    crit_is(
        &goal,
        "[ \"$1\" != config ] || exit 1\nexec \"$CRIT\" \"$@\"",
    );
    nothing(review(&goal, "echo finish"));
}

/// The comments as crit gives them, and what the worker reads of them
#[test]
fn review_in_crit_passes_on_comments_as_crit_has_them() {
    let goal = goal();
    let tip = goal.tip("pefleet/a");
    let line = |more: Value| {
        let mut comment = json!({"scope": "line", "path": "a", "start_line": 1, "end_line": 1, "body": "b", "head_sha": tip});
        for (key, value) in more.as_object().unwrap() {
            comment[key] = value.clone();
        }
        comment
    };
    for (comments, out) in [
        (json!([line(json!({"start_line": 3}))]), "- a:3: b"),
        (
            json!([line(json!({"start_line": "2", "end_line": 4}))]),
            "- a:2: b",
        ),
        (json!([line(json!({"path": null}))]), "- null:1: b"),
        (
            json!([line(json!({"head_sha": null}))]),
            "- a:1 (not about a commit): b",
        ),
        (
            json!([line(json!({"head_sha": false}))]),
            "- a:1 (not about a commit): b",
        ),
        (
            json!([line(json!({"head_sha": 5}))]),
            "- a:1 (in commit 5): b",
        ),
        (
            json!([line(json!({"side": "new", "quote": ""}))]),
            "- a:1: b",
        ),
        (
            json!([line(json!({"quote": "x\r\ny\n", "body": "1\n\n2"}))]),
            "- a:1: about \"x\n  y\n  \": 1\n  \n  2",
        ),
        (
            json!([line(json!({"replies": [{"body": "r1"}, {"body": "r\n2"}]}))]),
            "- a:1: b\n  Reply: r1\n  Reply: r\n  2",
        ),
        (json!([line(json!({"replies": null}))]), "- a:1: b"),
        (json!([line(json!({"replies": []}))]), "- a:1: b"),
        (
            json!([{"scope": "file", "body": "b", "head_sha": tip}]),
            "- In general: b",
        ),
        (
            json!({"one": {"scope": "file", "path": "p", "body": "b", "head_sha": tip}}),
            "- p: b",
        ),
        (
            json!([line(json!({})), line(json!({"path": "c"}))]),
            "- a:1: b\n- c:1: b",
        ),
    ] {
        self::comments(&goal, &comments);
        let said = ends(review(&goal, "echo finish"), 10, "");
        assert_eq!(said.out, format!("{out}\n"), "{comments}");
    }
    for comments in [
        json!([line(json!({"body": 1}))]),
        json!([line(json!({"quote": ["x"]}))]),
        json!([{"scope": "file", "path": 1, "body": "b"}]),
        json!([line(json!({"replies": [{"body": null}]}))]),
        json!(["x"]),
        // A good one beside it is not enough.
        json!([line(json!({})), line(json!({"body": 1}))]),
    ] {
        self::comments(&goal, &comments);
        let said = review(&goal, "echo finish");
        assert_eq!((said.code, &*said.out), (Some(1), ""), "{comments}");
    }
    // crit has not approved, and then says that there is no comment, or no list.
    self::comments(&goal, &json!([line(json!({}))]));
    let says = |text: &str| {
        let script = format!(
            "[ \"$1\" != comments ] || {{ echo '{text}'; exit 0; }}\nexec \"$CRIT\" \"$@\""
        );
        crit_is(&goal, &script);
        review(&goal, "echo finish")
    };
    no_result(
        says("[]"),
        "There is no open comment in crit, and no approval either.",
    );
    let said = says("not json");
    assert_eq!((said.code, &*said.out), (Some(1), ""));
}

/// The story that the worker has written about the commits of the review, as `examples/crit-story.md` asks
fn story(goal: &Goal, from: &str, to: &str, story: &Value) {
    let stories = goal.state("crit-story");
    fs::create_dir_all(&stories).unwrap();
    fs::write(
        stories.join(format!("{from}..{to}.json")),
        story.to_string(),
    )
    .unwrap();
}

fn prologue() -> Value {
    json!({"prologue": {"title": "T", "overview": "O", "key_changes": ["k"], "risks": ["r"]}})
}

/// What crit has shown in the review, if it had a story
fn shown(goal: &Goal) -> String {
    fs::read_to_string(goal.stub("crit-shown")).unwrap_or_default()
}

#[test]
fn review_in_crit_with_a_story_of_the_worker() {
    let mut goal = goal();
    let (base, tip) = (goal.base().to_string(), goal.tip("pefleet/a"));
    // Nobody has asked the worker for one.
    let said = nothing(review(&goal, "echo finish"));
    assert!(!said.err.contains("story"), "{}", said.err);
    fs::create_dir(goal.state("crit-story")).unwrap();
    story(&goal, &base, &base, &prologue());
    ends(review(&goal, "echo finish"), 0, NO_STORY);
    assert!(!calls(&goal).contains(": story "), "{}", calls(&goal));
    assert_eq!(shown(&goal), "");

    // crit takes it, but it leaves out a place. Its notes are passed on, and gh gets no account.
    for name in [
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "GH_ENTERPRISE_TOKEN",
        "GITHUB_ENTERPRISE_TOKEN",
    ] {
        set(&mut goal, name, "secret");
    }
    crit_is(
        &goal,
        "if [ \"$1\" = story ]; then echo 'note: a note' >&2; printf %s \"${GH_TOKEN-}${GITHUB_TOKEN-}${GH_ENTERPRISE_TOKEN-}${GITHUB_ENTERPRISE_TOKEN-}\" > \"$STUB/tokens\"; fi
exec \"$CRIT\" \"$@\"",
    );
    story(&goal, &base, &tip, &prologue());
    let said = nothing(review(&goal, "echo finish"));
    let told = "Giving crit the story of the worker ...
note: a note
The story leaves out 1 of the changed places. crit shows them under \"Support\".
";
    assert!(said.err.starts_with(told), "{}", said.err);
    assert_eq!(fs::read_to_string(goal.stub("tokens")).unwrap(), "");
    assert_eq!(shown(&goal), prologue().to_string());
    // The server that the story has started was ended, and the review has had one of its own.
    assert!(!said.err.contains("ran before"), "{}", said.err);
    has_ended(&goal);

    let mut whole = prologue();
    whole["support"] = json!([]);
    story(&goal, &base, &tip, &whole);
    let said = nothing(review(&goal, "echo finish"));
    assert!(!said.err.contains("leaves out"), "{}", said.err);
    assert_eq!(shown(&goal), whole.to_string());
    has_ended(&goal);
}

#[test]
fn review_in_crit_opens_without_a_story_that_crit_does_not_take() {
    let goal = goal();
    story(&goal, goal.base(), &goal.tip("pefleet/a"), &json!({}));
    let said = nothing(review(&goal, "echo finish"));
    let told = "Giving crit the story of the worker ...
crit did not take the story of the worker. The review opens all the same. crit said:
{\"ok\":false,\"indexed\":3,\"placed\":0}
story prologue must include title, overview, key_changes, and risks
";
    assert!(said.err.starts_with(told), "{}", said.err);
    assert_eq!(shown(&goal), "");
    has_ended(&goal);
}

#[test]
fn review_in_crit_names_changes_that_no_story_shows() {
    let mut goal = goal();
    let from = goal.tip("pefleet/a");
    fs::write(goal.worktree().join("bin"), b"a\0b\n").unwrap();
    goal.git_in("a", &["add", "bin"]);
    goal.git_in("a", &["update-index", "--chmod=+x", "one.txt"]);
    goal.git_in("a", &["mv", "ui/two.txt", "ui/three.txt"]);
    goal.git_in("a", &["commit", "-q", "-m", "no lines"]);
    let to = goal.tip("pefleet/a");
    set(&mut goal, "PEFLEET_SHOW_FROM", &from);
    set(&mut goal, "PEFLEET_SHOW_TO", &to);
    let mut whole = prologue();
    whole["support"] = json!([]);
    story(&goal, &from, &to, &whole);
    let said = nothing(review(&goal, "echo finish"));
    let told = "No story shows these changes, because they have no lines, such as a binary file, a new name or another mode.
Files are in crit's view of the whole diff:
bin
one.txt
ui/{two.txt => three.txt}
mode change 100644 => 100755 one.txt
";
    assert!(said.err.contains(told), "{}", said.err);
}

/// The server that a story has started does not end when it is told to. It is killed, and the review has a server of its own.
#[test]
fn review_in_crit_after_a_story_whose_server_does_not_end() {
    let goal = goal();
    story(&goal, goal.base(), &goal.tip("pefleet/a"), &prologue());
    crit_is(
        &goal,
        "if [ \"$1\" = story ]; then
  trap '' TERM; \"$CRIT\" \"$@\"; said=$?; cp \"$STUB/crit-server\" \"$STUB/story-server\"; exit $said
fi
exec \"$CRIT\" \"$@\"",
    );
    let said = nothing(review(&goal, "echo finish"));
    let story = fs::read_to_string(goal.stub("story-server")).unwrap();
    assert!(!runs(story.trim()), "the server of the story still runs");
    assert!(!said.err.contains("does not end"), "{}", said.err);
    assert!(!said.err.contains("Connected to"), "{}", said.err);
    has_ended(&goal);
}

const FINISH: &str = r#"
for i in {1..200}; do [ -s "$PEFLEET_SHOW_ADDRESS" ] && break; sleep .02; done
cp "$REVIEW" "$STUB/opened"
echo finish"#;

fn questions(goal: &Goal, initial: Value) -> Value {
    fs::write(goal.stub("crit-initial"), initial.to_string()).unwrap();
    fs::write(
        goal.stub("crit-config.json"),
        json!({"output":goal.stub("")}).to_string(),
    )
    .unwrap();
    let first = ends(review(goal, FINISH), 10, "");
    let round = first
        .out
        .lines()
        .find_map(|l| l.strip_prefix("crit round "))
        .expect(&first.out);
    json!({"version":1,"round":round,"from":goal.base(),"to":goal.tip("pefleet/a"),
        "answers":[{"key":"1","body":"Yes.\nMore here."}]})
}

fn answer(goal: &Goal, data: &Value) {
    fs::write(goal.state("crit-answers.json"), data.to_string()).unwrap();
}

fn opened(goal: &Goal) -> Value {
    serde_json::from_slice(&fs::read(goal.stub("opened")).unwrap()).unwrap()
}

#[test]
fn crit_answers_only_the_selected_thread_and_keeps_later_human_replies() {
    let goal = goal();
    let data = questions(
        &goal,
        json!({"files":{
        "a":{"comments":[{"id":"c_ab","start_line":1,"end_line":1,"body":"Why?"}]},
        "b":{"comments":[{"id":"c_ab","start_line":0,"body":"Why?"}]}}}),
    );
    answer(&goal, &data);
    let mixed = ends(review(&goal, FINISH), 10, "");
    assert!(
        mixed.out.contains("- b ") && !mixed.out.contains("- a:"),
        "{}",
        mixed.out
    );
    let seen = opened(&goal);
    assert_eq!(
        seen["files"]["a"]["comments"][0]["replies"][0]["body"],
        "Yes.\nMore here."
    );
    assert!(seen["files"]["b"]["comments"][0]["replies"].is_null());
    let later = FINISH.replace("echo finish", r#"jq '.files.a.comments[0].replies += [{id:"rp_ff",author:"pefleet worker",body:"Yes.\nMore here."}]' "$REVIEW" > "$REVIEW.tmp"
mv "$REVIEW.tmp" "$REVIEW"
echo finish"#);
    let again = ends(review(&goal, &later), 10, "");
    assert!(
        again.out.contains("- a:1") && again.out.contains("Reply: Yes."),
        "{}",
        again.out
    );
    assert_eq!(calls(&goal).matches(": comment ").count(), 1);
}

#[test]
fn crit_answers_survive_a_lost_response_and_a_reopened_review() {
    let goal = goal();
    let data = questions(
        &goal,
        json!({"files":{},"review_comments":[{"id":"r_ab","scope":"review","body":"Why?"}]}),
    );
    answer(&goal, &data);
    fs::write(goal.stub("lost"), "").unwrap();
    no_result(
        review(&goal, &FINISH.replace("echo finish", "echo stop")),
        "stopped",
    );
    for _ in 0..2 {
        ends(review(&goal, FINISH), 0, "");
        assert_eq!(
            opened(&goal)["review_comments"][0]["replies"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
    assert_eq!(calls(&goal).matches(": comment ").count(), 1);
}

#[test]
fn crit_answers_reject_stale_duplicate_and_changed_questions() {
    let goal = goal();
    let mut data = questions(
        &goal,
        json!({"files":{},"review_comments":[{"id":"r_ab","scope":"review","body":"Why?"}]}),
    );
    for kind in ["wrong range", "expired", "duplicate", "unknown", "changed"] {
        let mut wrong = data.clone();
        match kind {
            "wrong range" => wrong["to"] = json!(goal.base()),
            "expired" => wrong["round"] = json!("old"),
            "duplicate" => wrong["answers"] = json!([data["answers"][0], data["answers"][0]]),
            "unknown" => wrong["answers"][0]["key"] = json!("5"),
            _ => {
                let mut edited = opened(&goal);
                edited["review_comments"][0]["body"] = json!("Edited");
                fs::write(
                    fs::read_to_string(goal.stub("crit-path")).unwrap().trim(),
                    edited.to_string(),
                )
                .unwrap();
            }
        }
        answer(&goal, &wrong);
        let said = ends(review(&goal, FINISH), 10, "");
        data["round"] = json!(
            said.out
                .lines()
                .find_map(|l| l.strip_prefix("crit round "))
                .unwrap()
        );
        assert!(!calls(&goal).contains(": comment "), "{kind}");
    }
    answer(&goal, &data);
    fs::write(goal.stub("refuse"), "").unwrap();
    assert!(ends(review(&goal, FINISH), 10, "").out.contains("Edited"));
    assert_eq!(calls(&goal).matches(": comment ").count(), 1);
}

#[test]
fn crit_answers_for_files_need_the_same_contents() {
    use sha2::{Digest, Sha256};
    let mut goal = goal();
    let path = goal.path("plan");
    fs::write(&path, "one").unwrap();
    set(&mut goal, "PEFLEET_SHOW_FILES", path.to_str().unwrap());
    set(&mut goal, "PEFLEET_SHOW_FROM", "");
    set(&mut goal, "PEFLEET_SHOW_TO", "");
    let mut data = questions(
        &goal,
        json!({"files":{},"review_comments":[{"id":"r_ab","scope":"review","body":"Why?"}]}),
    );
    data.as_object_mut().unwrap().remove("from");
    data.as_object_mut().unwrap().remove("to");
    data["files"] = json!([format!("{:x}", Sha256::digest(b"one"))]);
    answer(&goal, &data);
    fs::write(&path, "two").unwrap();
    ends(review(&goal, FINISH), 10, "");
    assert!(!calls(&goal).contains(": comment "));
    fs::write(&path, "one").unwrap();
    let again = ends(review(&goal, FINISH), 10, "");
    data["round"] = json!(
        again
            .out
            .lines()
            .find_map(|l| l.strip_prefix("crit round "))
            .unwrap()
    );
    answer(&goal, &data);
    ends(review(&goal, FINISH), 0, "");
}

#[test]
fn crit_answers_do_not_claim_a_persons_reply_after_a_failed_send() {
    let goal = goal();
    let data = questions(
        &goal,
        json!({"files":{},"review_comments":[{"id":"r_a","scope":"review","body":"Why?"}]}),
    );
    answer(&goal, &data);
    fs::write(goal.stub("refuse"), "").unwrap();
    let later=FINISH.replace("echo finish",r#"jq '.review_comments[0].replies = [{id:"rp_ff",author:"pefleet worker",body:"Yes.\nMore here."}]' "$REVIEW" > "$REVIEW.tmp"
mv "$REVIEW.tmp" "$REVIEW"
echo finish"#);
    let said = ends(review(&goal, &later), 10, "");
    assert!(said.out.contains("Reply: Yes."));
}

#[test]
fn crit_answers_do_not_send_back_a_superseded_review() {
    let goal = goal();
    let data = questions(
        &goal,
        json!({"files":{},"review_comments":[{"id":"r_a","scope":"review","body":"Why?"}]}),
    );
    answer(&goal, &data);
    let later = FINISH.replace(
        "echo finish",
        r#"for record in "$PEFLEET_GOAL_STATE"/crit-round/*.json; do
jq '.active="another"' "$record" > "$record.tmp"
mv "$record.tmp" "$record"
done
echo finish"#,
    );
    no_result(review(&goal, &later), "cannot verify");
}

#[test]
fn crit_answers_preserve_receipts_when_git_stops_answering() {
    let goal = goal();
    let data = questions(
        &goal,
        json!({"files":{},"review_comments":[{"id":"r_a","scope":"review","body":"Why?"}]}),
    );
    answer(&goal, &data);
    let later = FINISH.replace(
        "echo finish",
        r#"printf '#!/bin/bash\nexit 1\n' > "$STUB/../crit/git"
chmod +x "$STUB/../crit/git"
echo finish"#,
    );
    no_result(review(&goal, &later), "cannot verify");
    fs::remove_file(goal.path("crit/git")).unwrap();
    ends(review(&goal, FINISH), 0, "");
    assert_eq!(calls(&goal).matches(": comment ").count(), 1);
}
