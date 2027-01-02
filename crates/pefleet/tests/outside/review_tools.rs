//! Reviews of goals at a gate in a tool of the person: `pefleet review`, and `r` in `inbox`. The tool is mostly a script of
//! a few lines, and once the one for crit, with `tests/fake-crit`.

use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use crate::common::pty::Pty;
use crate::common::{read, root, script, write};
use crate::inbox::{waiting_daemon, write_card};
use crate::scene::{Scene, play_on_one_terminal};

/// It writes down what it was asked to show, and waits for the file `finish-<commit>`, or `finish-files`, of the test. The
/// first line there is how it ends, and the rest is what the person has written.
const TOOL: &str = r#"
echo "$$ $PEFLEET_SHOW_FROM $PEFLEET_SHOW_TO $PEFLEET_SHOW_FILES" >> "$STUB/shown.log"
echo "http://localhost:5$$/" > "$PEFLEET_SHOW_ADDRESS"
finish="$STUB/finish-${PEFLEET_SHOW_TO:-files}"
until [ -s "$finish" ]; do [ -d "$STUB" ] || exit 1; sleep 0.05; done
sed 1d "$finish"
exit "$(head -n 1 "$finish")"
"#;

/// The goal `a` with a commit at the gate `look`, and the tool
fn at_gate(s: &mut Scene, gate: &Value) {
    s.repository();
    s.extension("review/x", TOOL);
    s.set("PEFLEET_REVIEW_TOOL", "review/x");
    s.set("STUB", s.stage.stub.clone().to_str().unwrap());
    s.steps(&json!([{"name": "impl", "prompt": "I", "done_when": {"artifacts": ["{{state}}/design.md"]}}, gate]));
    s.run("add a A --steps-file steps.json");
    fs::create_dir_all(s.goal_dir("a")).unwrap();
    write(&s.goal_dir("a").join("design.md"), "plan\n");
    let asks = gate["only_if_asked"] == true;
    s.behave("a", if asks { "working" } else { "commit:work.txt" });
    s.run("tick");
    if asks {
        let card = json!({"title": "Which?", "about": "A", "decide": "1. Old or new?", "recommend": "1: new", "purpose":"Check the change","progress":"Built","obstacle":"Review pending","reason":"Checks passed","waits":"Release pending","unsure": "U"});
        write(&s.dir().join("card.json"), &card.to_string());
        s.run(&format!("card --goal a --commit {} card.json", tip(s)));
        s.finish("a");
    }
    s.run("tick");
    assert_eq!(s.status("a"), "gate", "{}", s.log());
}

fn usual_gate() -> Value {
    json!({"name": "look", "type": "gate"})
}

fn tip(s: &Scene) -> String {
    s.tip("pefleet/a").trim().into()
}

/// The person finishes the review of this commit, or of the `files`.
fn finish(s: &Scene, shown: &str, said: &str) {
    write(&s.stage.stub.join(format!("finish-{shown}")), said);
}

/// One line for each time that the tool was started: its process, and what it had to show
fn shown(s: &Scene) -> Vec<String> {
    let log = read(&s.stage.stub.join("shown.log"));
    log.lines().map(String::from).collect()
}

fn is_alive(s: &Scene, started: &str) -> bool {
    let pid = started.split(' ').next().unwrap();
    s.run_script(
        &format!("kill -0 {pid} 2>/dev/null && echo yes || echo no"),
        &[],
    ) == "yes\n"
}

/// The records of the reviews of `a`, the oldest first
fn records(s: &Scene) -> Vec<Value> {
    let dirs = fs::read_dir(s.home().join("reviews/a"))
        .into_iter()
        .flatten();
    let mut dirs: Vec<PathBuf> = dirs.map(|dir| dir.unwrap().path()).collect();
    dirs.retain(|dir| dir.is_dir());
    dirs.sort();
    dirs.iter()
        .map(|dir| serde_json::from_str(&read(&dir.join("review.json"))).unwrap())
        .collect()
}

#[track_caller]
fn wait_for_end(s: &Scene, how: &str) -> Value {
    s.wait_until(&format!("the last review has ended: {how}"), || {
        records(s)
            .last()
            .is_some_and(|last| last["ended"]["how"] == how)
    });
    records(s).pop().unwrap()
}

fn verdicts(s: &Scene) -> usize {
    let files = fs::read_dir(s.home().join("verdicts"))
        .into_iter()
        .flatten();
    files
        .filter(|file| file.as_ref().unwrap().path().is_file())
        .count()
}

/// The goal went back, and its worker has heard of it.
#[track_caller]
fn wait_for_request(s: &Scene) {
    s.wait_until("the worker hears it", || {
        s.step("a") == "1/2 impl" && s.last_request("a").contains("(from look)")
    });
}

fn press(view: &mut Pty, keys: &str) {
    // A person sees first what the keys are for.
    thread::sleep(Duration::from_millis(500));
    view.keys.write_all(keys.as_bytes()).unwrap();
}

#[test]
fn comments_of_a_finished_review_send_the_goal_back() {
    play_on_one_terminal(|s| {
        at_gate(s, &usual_gate());
        let _daemon = waiting_daemon(s);
        // Two at the same moment
        let both = r#"pefleet review a > "$STUB/one" & pefleet review a; wait; cat "$STUB/one""#;
        let said = s.run_script(both, &[]);
        let addresses: Vec<&str> = said.lines().collect();
        assert_eq!(addresses.len(), 2, "{said}");
        assert!(addresses[0].starts_with("http://localhost:5"), "{said}");
        assert_eq!(addresses[0], addresses[1]);
        let commit = tip(s);
        let started = shown(s);
        assert_eq!(started.len(), 1, "{started:?}");
        let range = format!(" {} {commit} ", s.tip("main").trim());
        assert!(started[0].ends_with(&range), "{started:?}");

        s.behave("a", "working");
        let long = "x".repeat(6000);
        finish(
            s,
            &commit,
            &format!("10\n- work.txt:1: Why?\n  {long}\n- work.txt:2: \u{1b}[31mNo\n"),
        );
        wait_for_request(s);
        let request = s.last_request("a");
        assert!(
            request.contains(&format!("a review of commit {commit}")),
            "{request}"
        );
        assert!(
            request.contains("work.txt:1: Why?") && request.contains("work.txt:2: No"),
            "{request}"
        );
        assert!(request.contains(&long), "the comments are not cut");
        assert!(s.log().contains(" x"), "{}", s.log());
        assert!(!is_alive(s, &started[0]));
    });
}

#[test]
fn without_comments_nothing_is_approved_and_without_a_result_nothing_is_said() {
    play_on_one_terminal(|s| {
        at_gate(s, &usual_gate());
        let _daemon = waiting_daemon(s);
        let commit = tip(s);
        s.run("review a");
        finish(s, &commit, "0\n");
        wait_for_end(s, "nothing");
        assert_eq!((verdicts(s), s.status("a")), (0, "gate".into()));
        let inbox = s.run("inbox");
        assert!(inbox.contains("without a comment"), "{inbox}");

        for (end, why) in [
            ("1\noops\n", "it has ended with 1"),
            ("10\n", "does not say which"),
        ] {
            finish(s, &commit, end);
            let said = s.refused("review a --wait");
            assert!(said.contains(why), "{said}");
            assert!(s.run("inbox").contains("ended without a result"));
        }
        assert_eq!((verdicts(s), s.status("a")), (0, "gate".into()));
    });
}

#[test]
fn comments_that_cannot_be_sent_at_once_wait_for_the_person() {
    play_on_one_terminal(|s| {
        at_gate(s, &usual_gate());
        let commit = tip(s);
        s.run("review a");
        finish(s, &commit, "10\n- one\n");
        let ended = wait_for_end(s, "comments");
        s.wait_until("it says why", || {
            records(s)[0]["ended"]["why"]
                .as_str()
                .unwrap()
                .contains("No daemon")
        });
        assert_eq!(ended["to"], commit);
        // With a daemon, but somebody commits during the review
        let _daemon = waiting_daemon(s);
        fs::remove_file(s.stage.stub.join(format!("finish-{commit}"))).unwrap();
        s.run("review a --again");
        s.git("-C ../repo.worktrees/a commit -q --allow-empty -m later");
        let said = s.run("review a");
        assert!(said.contains("review a --again"), "{said}");
        assert_eq!(shown(s).len(), 2);
        finish(s, &commit, "10\n- one\n");
        s.wait_until("its comments wait as well", || {
            records(s).last().unwrap()["ended"]["why"]
                .as_str()
                .is_some_and(|why| why.contains("has changed during the review"))
        });
        assert_eq!((verdicts(s), s.status("a")), (0, "gate".into()));

        // Of two reviews of the same work, the later one counts, and there is nothing to add.
        s.behave("a", "working");
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("1 line from your review in x");
        press(&mut view, "n");
        view.wait_until_it_shows(
            "back to impl with 1 line from your review in x. Anything to add?",
        );
        press(&mut view, "\r");
        wait_for_request(s);
        assert_eq!(s.last_request("a").matches("- one").count(), 1);
    });
}

#[test]
fn a_question_that_waits_for_the_worker_is_no_answer_to_a_review() {
    play_on_one_terminal(|s| {
        at_gate(s, &usual_gate());
        s.run("review a");
        finish(s, &tip(s), "10\n- one\n");
        wait_for_end(s, "comments");
        let since = s.goal("a")["gate_since"].clone();
        let question = json!({"goal": "a", "gate": "look", "since": since, "verdict": "ask",
            "feedback": "Why?", "source": "inbox"});
        let file = format!("verdicts/inbox-a-{since}.json");
        write(&s.home().join(file), &question.to_string());
        let shown = s.run("inbox");
        assert!(shown.contains("YOUR QUESTION FOR ITS WORKER"), "{shown}");
        assert!(shown.contains("1 line from your review in x"), "{shown}");
        assert!(!shown.contains("not in your answer"), "{shown}");
    });
}

#[test]
fn a_review_that_nobody_needs_ends_with_its_tool() {
    play_on_one_terminal(|s| {
        at_gate(s, &usual_gate());
        s.run("review a");
        s.run("review a --end");
        assert_eq!(records(s)[0]["ended"]["how"], "left");
        assert!(!is_alive(s, &shown(s)[0]));
        assert!(!s.run("inbox").contains("REVIEW"));
        assert!(
            s.refused("review a --end")
                .contains("no review of a is open")
        );

        s.run("review a");
        // The process that waits is killed. The tool stays, and the next one is another one.
        let tool = shown(s)[1].split(' ').next().unwrap().to_string();
        let pid = s.run_script(&format!("ps -o ppid= -p {tool}"), &[]);
        s.run_script(&format!("kill -9 {}", pid.trim()), &[]);
        s.wait_until("it counts as broken off", || {
            s.run("inbox").contains("is gone")
        });
        s.run("review a");
        assert_eq!(shown(s).len(), 3);
        // Nobody else ends this one.
        s.run_script(
            &format!("kill {}", shown(s)[1].split(' ').next().unwrap()),
            &[],
        );

        s.run("approve a");
        let last = wait_for_end(s, "left");
        assert!(
            last["ended"]["why"]
                .as_str()
                .unwrap()
                .contains("the goal has moved on"),
            "{last}"
        );
        assert!(!is_alive(s, &shown(s)[2]));
        let said = s.refused("review a");
        assert!(
            said.contains("a is neither waiting at a gate nor parked"),
            "{said}"
        );
        s.run("rm a");
        assert!(!s.home().join("reviews/a").exists());
    });
}

#[test]
fn a_gate_for_questions_shows_the_files_and_the_comments_are_the_answer() {
    play_on_one_terminal(|s| {
        at_gate(
            s,
            &json!({"name": "look", "type": "gate", "only_if_asked": true}),
        );
        let _daemon = waiting_daemon(s);
        s.run("review a");
        let design = s.goal_dir("a").join("design.md").canonicalize().unwrap();
        let started = &shown(s)[0];
        assert!(
            started.ends_with(&format!("   {}", design.display())),
            "{started}"
        );
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("is open in x");
        write(&design, "another plan\n");
        finish(s, "files", "10\n- design.md:1: Which?\n");
        wait_for_end(s, "comments");
        view.wait_until_it_shows("a sends them to the worker");
        assert_eq!(verdicts(s), 0);
        s.behave("a", "working");
        press(&mut view, "a");
        view.wait_until_it_shows("Your answer for the worker of a with 1 line");
        press(&mut view, "As you say.");
        press(&mut view, "\r");
        wait_for_request(s);
        let request = s.last_request("a");
        assert!(
            request.contains("As you say.") && request.contains("- design.md:1: Which?"),
            "{request}"
        );
    });
}

#[test]
fn each_part_of_a_split_goal_can_be_reviewed_by_itself() {
    play_on_one_terminal(|s| {
        at_gate(s, &usual_gate());
        s.git("-C ../repo.worktrees/a commit -q --allow-empty -m more");
        for (name, from) in [("a-1", "main"), ("a-2", "pefleet/a-1")] {
            s.git(&format!("checkout -q -b pefleet/{name} {from}"));
            write(&s.dir().join(format!("{name}.txt")), name);
            s.git("add .");
            s.git(&format!("commit -q -m {name}"));
        }
        s.git("checkout -q main");
        let part = |name: &str, base: &str| json!({"name": name, "branch": format!("pefleet/{name}"), "base": base, "releasable_why": "w"});
        let segments = json!({"segments": [part("a-1", "main"), part("a-2", "pefleet/a-1")]});
        write(
            &s.goal_dir("a").join("segments.json"),
            &segments.to_string(),
        );
        let _daemon = waiting_daemon(s);
        let said = s.run("review a --part a-1");
        assert!(said.starts_with("http://"), "{said}");
        let (one, two) = (s.tip("pefleet/a-1"), s.tip("pefleet/a-2"));
        let (one, two) = (one.trim(), two.trim());

        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("The review of a-1 is open in x");
        press(&mut view, "r");
        view.wait_until_it_shows("Review which? 1 a-1  2 a-2  0 the whole");
        press(&mut view, "2");
        view.wait_until_it_shows("The review of a-2 is open in x");
        assert!(
            shown(s)[1].ends_with(&format!(" {one} {two} ")),
            "{:?}",
            shown(s)
        );
        finish(s, one, "10\n- first\n");
        finish(s, two, "10\n- second\n");
        view.wait_until_it_shows("of a-1 (");
        view.wait_until_it_shows("of a-2 (");
        assert_eq!((verdicts(s), s.status("a")), (0, "gate".into()));
        let about_parts = |record: &Value| {
            let why = record["ended"]["why"].as_str().unwrap();
            why.contains("about one part")
        };
        assert!(records(s).iter().all(about_parts), "{:?}", records(s));
        s.behave("a", "working");
        press(&mut view, "n");
        view.wait_until_it_shows("with 2 lines from your review in x");
        press(&mut view, "Both\r");
        press(&mut view, "\r");
        wait_for_request(s);
        let request = s.last_request("a");
        for what in [
            "Both",
            "- first",
            "- second",
            "on the branch pefleet/a-2 (a-2)",
        ] {
            assert!(request.contains(what), "no {what:?} in {request}");
        }
    });
}

#[test]
fn one_key_opens_the_review_and_the_address_is_in_view() {
    play_on_one_terminal(|s| {
        at_gate(s, &usual_gate());
        let _daemon = waiting_daemon(s);
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("r review");
        press(&mut view, "r");
        view.wait_until_it_shows("http://localhost:5");
        press(&mut view, "r");
        view.wait_until_it_shows("It is open in x: http://localhost:5");
        assert_eq!(shown(s).len(), 1);
        s.git("-C ../repo.worktrees/a commit -q --allow-empty -m later");
        press(&mut view, "r");
        view.wait_until_it_shows("End it and open another one?");
        press(&mut view, "\r");
        s.wait_until("another one is open", || shown(s).len() == 2);
        assert!(!is_alive(s, &shown(s)[0]));
        assert!(shown(s)[1].contains(&tip(s)));

        // This view has not sent the answer itself, but it is that of the person.
        s.behave("a", "working");
        s.before_git("no such question", 1, "");
        finish(s, &tip(s), "10\n- one\n");
        wait_for_request(s);
        view.wait_until_it_shows("nothing needs you");
    });
}

#[test]
fn a_tool_can_have_the_terminal() {
    play_on_one_terminal(|s| {
        at_gate(s, &usual_gate());
        // The example in the documentation, with an editor that adds a line
        let page = fs::read_to_string(root().join("docs/GATES.md")).unwrap();
        let example = page
            .split("```bash\n")
            .find(|part| part.starts_with("#!") && part.contains("pefleet-review: terminal"));
        let example = example.expect("an example").split("```").next().unwrap();
        s.extension_as_it_is("review/editor", example);
        s.set("PEFLEET_REVIEW_TOOL", "review/editor");
        let editor = s.stage.stub.join("editor");
        script(
            &editor,
            "cp \"$1\" \"$STUB/before\"; read -r line; { echo \"$line\"; cat \"$STUB/before\"; } > \"$1\"",
        );
        s.set("EDITOR", editor.to_str().unwrap());
        let said = s.refused("review a");
        assert!(said.contains("needs a terminal"), "{said}");
        let _daemon = waiting_daemon(s);
        let (mut view, _inbox) = s.view_with_tty("inbox");
        view.wait_until_it_shows("r review");
        s.behave("a", "working");
        press(&mut view, "r");
        let before = s.stage.stub.join("before");
        s.wait_until("the editor is open", || before.exists());
        press(&mut view, "Too long\n");
        wait_for_request(s);
        assert!(read(&before).contains("work.txt"), "{}", read(&before));
        assert!(
            s.last_request("a").contains("Too long"),
            "{}",
            s.last_request("a")
        );
        view.wait_until_it_shows("Sent back with 1 line from your review in editor");
    });
}

#[test]
fn a_review_is_for_whoever_may_decide() {
    play_on_one_terminal(|s| {
        at_gate(s, &usual_gate());
        s.set("PEFLEET_REVIEW_TOOL", "review/none");
        assert!(s.refused("review a").contains("there is no such extension"));
        s.set("PEFLEET_REVIEW_TOOL", "");
        assert!(s.refused("review a").contains("no review tool is chosen"));
        assert!(!s.run("inbox").contains("REVIEW"));
        assert!(!s.home().join("reviews").exists());
        s.set("PEFLEET_REVIEW_TOOL", "review/x");
        s.transcript("a");
        s.set("CLAUDE_CODE_SESSION_ID", "a");
        let refused = s.refused("review a");
        assert!(
            refused.contains("the session of the worker of a"),
            "{refused}"
        );
        assert!(!s.home().join("reviews").exists());
    });
}

/// `extensions/review/crit` with a stand-in for crit
#[test]
fn comments_in_crit_go_to_the_worker() {
    play_on_one_terminal(|s| {
        with_crit(s);
        let _daemon = waiting_daemon(s);
        let commit = tip(s);
        let comments = json!([{"scope": "line", "path": "work.txt", "start_line": 2, "end_line": 4,
            "body": "Too long.\nSplit it", "head_sha": commit}]);
        write(
            &s.stage.stub.join("crit-comments.json"),
            &comments.to_string(),
        );
        script(
            &s.stage.stub.join("crit-person"),
            "until [ -e \"$STUB/done\" ]; do sleep 0.1; done; echo finish",
        );
        s.behave("a", "working");
        assert_eq!(s.run("review a"), "http://localhost:50195\n");
        write(&s.stage.stub.join("done"), "");
        wait_for_request(s);
        let request = s.last_request("a");
        let lines: Vec<&str> = request.lines().map(str::trim).collect();
        assert!(
            lines
                .join("\n")
                .contains("- work.txt:2-4: Too long.\nSplit it"),
            "{request}"
        );
    });
}

#[test]
fn crit_keeps_only_viewed_files_unchanged_by_rework() {
    play_on_one_terminal(|s| {
        with_crit(s);
        let stub = &s.stage.stub;
        let tree = s.worktree("a");
        write(&tree.join("keep me"), "same");
        write(&tree.join("unread"), "also same");
        s.git("-C ../repo.worktrees/a add .");
        s.git("-C ../repo.worktrees/a commit -qm more");
        write(
            &stub.join("crit-config.json"),
            &json!({"output": stub}).to_string(),
        );
        write(
            &stub.join("crit-comments.json"),
            r#"[{"body":"Fix work.txt"}]"#,
        );
        // The session named by fake-crit. Range reviews in crit 0.25.1 store these marks on disk.
        script(
            &stub.join("crit-person"),
            r#"
dir="$STUB/reviews/2a8eebe2edaa"
mkdir -p "$dir"
jq -n --arg cwd "$(pwd -P)" --arg range "range:$PEFLEET_SHOW_FROM..$PEFLEET_SHOW_TO" \
  '{cwd:$cwd,cli_args:[$range],review_comments:[{body:"old"}],viewed_files:{
    "keep me":{viewed:true,file_hash:"hash"},"work.txt":{viewed:true},"unread":{viewed:false}}}' > "$dir/review.json"
echo finish
"#,
        );
        s.run("review a --wait");
        write(&tree.join("work.txt"), "fixed");
        s.git("-C ../repo.worktrees/a commit -qam fix");
        write(&stub.join("crit-comments.json"), "[]");
        script(
            &stub.join("crit-person"),
            r#"
key=$(printf '%s\0\0range:%s..%s' "$(pwd -P)" "$PEFLEET_SHOW_FROM" "$PEFLEET_SHOW_TO" | shasum -a 256)
echo "${key:0:12}" > "$STUB/key"
cat "$STUB/reviews/${key:0:12}/review.json" > "$STUB/shown"
echo finish
"#,
        );
        s.run("review a --wait");
        let shown: Value = serde_json::from_str(&read(&stub.join("shown"))).unwrap();
        assert_eq!(
            shown["viewed_files"],
            json!({"keep me":{"viewed":true,"file_hash":"hash"}})
        );
        assert!(shown.get("review_comments").is_none());
        let last = records(s).pop().unwrap();
        let log = s.home().join(format!("reviews/a/{}-2/err", last["since"]));
        assert!(read(&log).contains("Carried over 1 viewed mark"));

        // Another writer has begun a fresh review and holds crit's lock before its first save.
        let dir = stub.join("reviews").join(read(&stub.join("key")).trim());
        fs::remove_file(dir.join("review.json")).unwrap();
        write(&dir.join("review.lock"), "");
        script(&stub.join("crit-person"), "echo finish");
        s.run("review a --wait");
        assert!(!dir.join("review.json").exists());
    });
}

/// The worker follows `examples/crit-story.md`, and `extensions/review/crit` gives its story to crit.
#[test]
fn a_story_of_the_worker_is_shown_only_with_the_commits_it_is_about() {
    play_on_one_terminal(|s| {
        let rules = s.home().join("rules");
        fs::create_dir_all(&rules).unwrap();
        fs::copy(root().join("examples/crit-story.md"), rules.join("impl.md")).unwrap();
        with_crit(s);
        // What the request tells the worker to run, and where the story goes then
        let request = s.last_request("a");
        let commands = request.lines().map(str::trim);
        let commands = commands.skip_while(|line| *line != "```bash").skip(1);
        let commands: Vec<_> = commands.take_while(|line| *line != "```").collect();
        let tree = s.worktree("a").display().to_string();
        let commands = format!("cd '{tree}' || exit 1\n{}", commands.join("\n"));
        let write_story = |text: &str| {
            let said = s.run_script(&commands, &[]);
            assert!(said.contains("# Author a crit story"), "{said}");
            let place = said.lines().last().unwrap();
            write(
                place.strip_prefix("The story goes to: ").unwrap().as_ref(),
                text,
            );
        };
        // The story that the person has seen
        script(&s.stage.stub.join("crit-person"), "echo finish");
        let review = || {
            s.run("review a --wait");
            assert_eq!(records(s).last().unwrap()["ended"]["how"], "nothing");
            read(&s.stage.stub.join("crit-shown"))
        };
        assert_eq!(review(), "", "nobody has asked for one");
        write_story("{}");
        assert_eq!(review(), "", "crit does not take it");
        let story = json!({"prologue": {"title": "T", "overview": "O", "key_changes": ["k"], "risks": ["r"]}});
        write_story(&story.to_string());
        assert_eq!(review(), story.to_string());
        let last = fs::read_dir(s.home().join("reviews/a")).unwrap();
        let last = last
            .map(|dir| dir.unwrap().path())
            .find(|dir| dir.ends_with(format!("{}-3", records(s)[2]["since"])));
        let said = read(&last.unwrap().join("err"));
        assert!(said.contains("leaves out 1 of the changed"), "{said}");
        // The worker commits again, for example on an errand. crit itself would take the old story.
        s.git(&format!("-C {tree} commit -q --allow-empty -m later"));
        assert_eq!(review(), "");
    });
}

fn with_crit(s: &mut Scene) {
    at_gate(s, &usual_gate());
    s.set("PEFLEET_REVIEW_TOOL", "review/crit");
    let bin = s.stage.dir.join("crit");
    fs::create_dir_all(&bin).unwrap();
    symlink(root().join("tests/fake-crit"), bin.join("crit")).unwrap();
    let path = s.run_script("printf %s \"$PATH\"", &[]);
    s.set("PATH", &format!("{}:{path}", bin.display()));
}

#[test]
fn comments_that_have_waited_go_along_with_those_of_a_later_review() {
    play_on_one_terminal(|s| {
        at_gate(s, &usual_gate());
        let first = tip(s);
        finish(s, &first, "10\n- first\n");
        s.run("review a --wait");
        s.git("-C ../repo.worktrees/a commit -q --allow-empty -m later");
        let _daemon = waiting_daemon(s);
        s.behave("a", "working");
        finish(s, &tip(s), "10\n- second\n");
        s.run("review a --wait");
        wait_for_request(s);
        let request = s.last_request("a");
        assert!(request.contains("- second"), "{request}");
        let old = format!("a review of commit {first}");
        assert!(
            request.contains(&old) && request.contains("- first"),
            "{request}"
        );
    });
}

#[test]
fn comments_that_are_not_in_an_answer_are_not_hidden() {
    play_on_one_terminal(|s| {
        at_gate(s, &usual_gate());
        s.set("PEFLEET_TICK_SECS", "60");
        let _daemon = waiting_daemon(s);
        s.run("review a");
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("is open in x");
        view.wait_until_it_shows("y yes");
        press(&mut view, "y");
        view.wait_until_it_shows("A review of it is still open.");
        press(&mut view, "\r");
        view.wait_until_it_shows("YOUR ANSWER");
        finish(s, &tip(s), "10\n- late\n");
        view.wait_until_it_shows("They are not in your answer. u takes that back.");
        press(&mut view, "u");
        view.wait_until_it_shows("n sends them to the worker.");
        // A decision by command does not have them, and says so.
        s.behave("a", "working");
        let said = s.run("reject a 'Do it again'");
        assert!(
            said.contains("nobody gets the 1 line from your review in x"),
            "{said}"
        );
    });
}

#[test]
fn older_work_is_noticed_at_a_gate_that_offers_no_review() {
    play_on_one_terminal(|s| {
        at_gate(
            s,
            &json!({"name": "look", "type": "gate", "quick_decision": true}),
        );
        assert!(!s.run("inbox").contains("REVIEW"));
        finish(s, &tip(s), "0\n");
        s.run("review a --wait");
        s.git("-C ../repo.worktrees/a commit -q --allow-empty -m later");
        let (mut view, _inbox) = s.view("inbox");
        let screen = view.wait_until_it_shows("and the work is at");
        assert!(!screen.contains("Approve it?"), "{screen}");
    });
}

#[test]
fn another_base_is_another_review_and_what_is_no_address_is_not_shown() {
    play_on_one_terminal(|s| {
        at_gate(s, &usual_gate());
        s.git("-C ../repo.worktrees/a commit -q --allow-empty -m later");
        s.run("review a");
        let said = s.run("review a --base pefleet/a~1");
        assert!(said.contains("compares with"), "{said}");
        assert_eq!(shown(s).len(), 1);
        s.run("review a --base pefleet/a~1 --again");
        let range = format!(" {} {} ", s.tip("pefleet/a~1").trim(), tip(s));
        assert!(shown(s)[1].ends_with(&range), "{:?}", shown(s));
        s.run("review a --end");

        s.extension(
            "review/x",
            "echo 'see the window' > \"$PEFLEET_SHOW_ADDRESS\"; exec sleep 30",
        );
        let said = s.refused("review a");
        assert!(said.contains("x has given no address"), "{said}");
        assert!(s.run("inbox").contains("has given no address"));
        s.run("review a --end");
    });
}

fn gate_with_review() -> Value {
    json!({"name": "look", "type": "gate", "needs_review": true})
}

/// The only goal as `state` has it
fn in_state(s: &Scene) -> Value {
    let state: Value = serde_json::from_str(&s.run("state")).unwrap();
    state["goals"][0].clone()
}

#[test]
fn a_gate_that_needs_a_review_opens_only_after_one_of_this_commit() {
    play_on_one_terminal(|s| {
        at_gate(s, &gate_with_review());
        assert!(s.run("gates").contains(r#""needs_review":true"#));
        let commands = |s: &Scene| in_state(s)["commands"].to_string();
        assert!(commands(s).contains("review a"), "{}", commands(s));
        let said = s.refused("approve a");
        assert!(said.contains("nobody has finished one of"), "{said}");
        assert!(said.contains("use approve a --without-review"), "{said}");
        // An open one is not enough.
        s.run("review a");
        s.refused("approve a");
        s.run("review a --end");
        s.refused("approve a");

        let seen = tip(s);
        finish(s, &seen, "0\n");
        let said = s.run("review a --wait");
        assert!(said.contains("approve a does"), "{said}");
        assert!(commands(s).contains("approve a"), "{}", commands(s));
        s.git("-C ../repo.worktrees/a commit -q --allow-empty -m later");
        let said = s.refused("approve a");
        let words = format!(
            "the review in x was of {}, and the branch is at {}",
            &seen[..7],
            &tip(s)[..7]
        );
        assert!(said.contains(&words), "{said}");
        write_card(s, "Approve this revision?");
        s.run(&format!("card --goal a --commit {} card.json", tip(s)));
        let shown = s.run("inbox");
        let order = [
            "REVIEW",
            "It is about",
            "opens it anew",
            "WHY NOW / EVIDENCE",
            "RECOMMENDED",
        ];
        assert!(
            order
                .map(|word| shown
                    .find(word)
                    .unwrap_or_else(|| panic!("no {word} in {shown}")))
                .is_sorted()
        );

        // With another base, it does not show the whole change.
        finish(s, &tip(s), "0\n");
        s.run("review a --base pefleet/a~1 --wait");
        s.refused("approve a");
        finish(s, &tip(s), "10\n- one\n");
        s.run("review a --wait");
        let said = s.refused("approve a");
        assert!(
            said.contains("comments that nobody has dealt with"),
            "{said}"
        );
        finish(s, &tip(s), "0\n");
        s.run("review a --wait");
        s.run("approve a");
        assert_eq!(s.status("a"), "done");
        assert_eq!(
            s.goal("a")["approvals"][0]["reviewed"],
            json!({"tool": "x", "commit": tip(s)})
        );
    });
}

#[test]
fn the_setting_counts_for_goals_that_wait_already_and_has_one_way_around() {
    play_on_one_terminal(|s| {
        at_gate(s, &usual_gate());
        s.set("PEFLEET_NEEDS_REVIEW", "1");
        s.set("PEFLEET_REVIEW_TOOL", "");
        let said = s.refused("approve a");
        assert!(said.contains("once PEFLEET_REVIEW_TOOL names"), "{said}");
        // What the person would have said in `inbox` before
        let since = s.goal("a")["gate_since"].clone();
        let verdict = |source: &str, name: &str| {
            let verdict = json!({"goal": "a", "gate": "look", "since": since, "verdict": "approve",
                "source": source, "commit": tip(s)});
            fs::create_dir_all(s.home().join("verdicts")).unwrap();
            write(
                &s.home().join(format!("verdicts/{name}.json")),
                &verdict.to_string(),
            );
            s.run("tick");
        };
        verdict("inbox", "one");
        assert_eq!(s.status("a"), "gate");
        assert!(
            s.log()
                .contains("VERDICT ignored: one.json (a needs a finished review"),
            "{}",
            s.log()
        );
        s.run("approve a --without-review");
        let line = format!(
            "APPROVE a: approved 2/2 look without a review at {}",
            &tip(s)[..7]
        );
        assert!(s.log().contains(&line), "{}", s.log());
        assert_eq!(s.goal("a")["approvals"][0]["without_review"], true);
    });
}

#[test]
fn a_goal_without_a_change_and_the_review_of_another_program_need_no_tool() {
    play_on_one_terminal(|s| {
        at_gate(s, &gate_with_review());
        let since = s.goal("a")["gate_since"].clone();
        let verdict = json!({"goal": "a", "gate": "look", "since": since, "verdict": "approve",
            "source": "web", "commit": tip(s)});
        fs::create_dir_all(s.home().join("verdicts")).unwrap();
        write(&s.home().join("verdicts/web.json"), &verdict.to_string());
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
    });
    play_on_one_terminal(|s| {
        at_gate(s, &gate_with_review());
        s.git("-C ../repo.worktrees/a reset -q --hard main");
        s.run("approve a");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn without_anything_to_compare_with_the_review_of_any_base_counts() {
    play_on_one_terminal(|s| {
        at_gate(s, &gate_with_review());
        // As for a goal that began at a tag
        s.edit("a", "target", Value::Null);
        let said = s.refused("approve a");
        assert!(said.contains("with review a --base REF"), "{said}");
        finish(s, &tip(s), "0\n");
        s.run("review a --base main --wait");
        s.run("approve a");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn a_yes_in_inbox_opens_the_review_that_is_missing_and_approves_after_it() {
    play_on_one_terminal(|s| {
        at_gate(s, &gate_with_review());
        let _daemon = waiting_daemon(s);
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("y opens it");
        press(&mut view, "y");
        view.wait_until_it_shows("http://localhost:5");
        assert_eq!((verdicts(s), shown(s).len()), (0, 1));
        finish(s, &tip(s), "0\n");
        view.wait_until_it_shows("without a comment. Approve it? y");
        press(&mut view, "y");
        view.wait_until_it_shows("Approve it at");
        press(&mut view, "\r");
        s.wait_until("it is approved", || s.status("a") == "done");
        assert_eq!(s.goal("a")["approvals"][0]["reviewed"]["tool"], "x");
    });
}

#[test]
fn every_part_of_a_split_goal_has_to_be_reviewed_or_the_whole() {
    play_on_one_terminal(|s| {
        at_gate(s, &gate_with_review());
        for (name, from) in [("a-1", "main"), ("a-2", "pefleet/a-1")] {
            s.git(&format!("checkout -q -b pefleet/{name} {from}"));
            write(&s.dir().join(format!("{name}.txt")), name);
            s.git("add .");
            s.git(&format!("commit -q -m {name}"));
        }
        // The last part has all that the goal has, and a fix on top.
        s.git("-C ../repo.worktrees/a reset -q --hard pefleet/a-2");
        s.git("commit -q --allow-empty -m fix");
        s.git("checkout -q main");
        let part = |name: &str, base: &str| json!({"name": name, "branch": format!("pefleet/{name}"), "base": base, "releasable_why": "w"});
        let segments = json!({"segments": [part("a-1", "main"), part("a-2", "pefleet/a-1")]});
        write(
            &s.goal_dir("a").join("segments.json"),
            &segments.to_string(),
        );
        let review = |name: &str, said: &str| {
            finish(s, s.tip(&format!("pefleet/{name}")).trim(), said);
            s.run(&format!("review a --part {name} --wait"));
        };
        review("a-1", "0\n");
        let said = s.refused("approve a");
        assert!(said.contains("these parts have none: a-2."), "{said}");
        review("a-2", "10\n- no\n");
        let said = s.refused("approve a");
        assert!(
            said.contains("comments that nobody has dealt with"),
            "{said}"
        );
        assert!(said.contains("with review a --part a-2"), "{said}");
        review("a-2", "0\n");
        // Nobody has seen this in any part.
        write(&s.worktree("a").join("later.txt"), "later");
        s.git("-C ../repo.worktrees/a add .");
        s.git("-C ../repo.worktrees/a commit -q -m later");
        let said = s.refused("approve a");
        assert!(said.contains("do not show everything"), "{said}");
        s.git("-C ../repo.worktrees/a reset -q --hard HEAD~1");
        s.run("approve a");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn a_commit_that_comes_while_a_text_is_typed_has_to_be_reviewed_too() {
    play_on_one_terminal(|s| {
        let gate = gate_with_review();
        at_gate(s, &gate);
        let steps = json!([{"name": "impl", "prompt": "I"}, gate, {"name": "land", "prompt": "L"}]);
        s.edit("a", "steps", steps);
        finish(s, &tip(s), "0\n");
        s.run("review a --wait");
        let typed = r#"(git -C ../repo.worktrees/a commit -q --allow-empty -m later; echo "Go on") | pefleet approve a --prompt-file - 2>&1 || true"#;
        let said = s.run_script(typed, &[]);
        assert!(said.contains("has to be looked at again"), "{said}");
        assert_eq!(s.status("a"), "gate");
    });
}

// --- A parked goal -------------------------------------------------------------------

/// The goal `a`, parked in its second step after the first has committed something, because a check of the second could not
/// find what it looks for. Once the file `pr` of the test is there, it can. With `committed` false, the goal has only one
/// step, which has committed nothing and asks a person.
fn parked(s: &mut Scene, committed: bool) {
    s.repository();
    s.extension("review/x", TOOL);
    s.extension(
        "pr",
        r#"[ -f "$STUB/pr" ] && exit 0; echo "no pull request"; exit 20"#,
    );
    s.set("PEFLEET_REVIEW_TOOL", "review/x");
    s.set("STUB", s.stage.stub.clone().to_str().unwrap());
    let steps = match committed {
        true => {
            json!([{"name": "design", "prompt": "D"}, {"name": "impl", "prompt": "I", "checks": ["pr"]}])
        }
        false => json!([{"name": "impl", "prompt": "I"}]),
    };
    s.steps(&steps);
    s.run("add a A --steps-file steps.json");
    if committed {
        s.behave("a", "commit:work.txt");
        s.run("tick");
        s.behave("a", "done");
    } else {
        s.behave("a", "human");
    }
    s.wait_until("it is parked", || {
        s.run("tick");
        s.status("a") == "park"
    });
}

#[test]
fn a_parked_goal_is_reviewed_and_accepted_with_a_yes_in_inbox() {
    play_on_one_terminal(|s| {
        parked(s, true);
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("r review");
        press(&mut view, "r");
        view.wait_until_it_shows("http://localhost:5");
        let range = format!(" {} {} ", s.tip("main").trim(), tip(s));
        assert!(shown(s)[0].ends_with(&range), "{:?}", shown(s));
        assert!(
            s.refused("back-to-gate a --idle old")
                .contains("review is open")
        );
        finish(s, &tip(s), "0\n");
        view.wait_until_it_shows("without a comment. Accept it? y");
        // Its check can find what it looks for by now.
        write(&s.stage.stub.join("pr"), "");
        press(&mut view, "y");
        view.wait_until_it_shows("as accept does?");
        press(&mut view, "\r");
        s.wait_until("it is accepted", || s.log().contains("ACCEPT a"));
        let results = s.run("wait --json --timeout-min 0");
        assert!(
            results.contains("decision_applied") && results.contains("\"action\":\"accepted\""),
            "{results}"
        );
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn comments_of_a_review_send_a_parked_goal_back_to_the_step_before() {
    play_on_one_terminal(|s| {
        parked(s, true);
        let commit = tip(s);
        s.run("review a");
        s.behave("a", "working");
        finish(s, &commit, "10\n- work.txt:1: Why?\n");
        s.wait_until("it is sent back", || s.log().contains("REJECT a"));
        s.run("tick");
        s.wait_until("the worker hears it", || {
            s.step("a") == "1/2 design" && s.last_request("a").contains("work.txt:1: Why?")
        });
        let request = s.last_request("a");
        assert!(
            request.contains(&format!("a review of commit {commit}")),
            "{request}"
        );
        // Without a daemon, because nothing has to wait for a round
        assert_eq!(verdicts(s), 0);
    });
}

#[test]
fn a_parked_goal_without_commits_of_its_own_offers_no_review() {
    play_on_one_terminal(|s| {
        parked(s, false);
        let said = s.refused("review a");
        assert!(
            said.contains("a has committed nothing of its own that git can show"),
            "{said}"
        );
        let (mut view, _inbox) = s.view("inbox");
        let screen = view.wait_until_it_shows("please choose an approach");
        assert!(!screen.contains("r review"), "{screen}");
        assert!(shown(s).is_empty());
    });
}

#[test]
fn reviewed_park_does_not_offer_a_vote_on_a_condition_or_two_meanings_for_yes() {
    play_on_one_terminal(|s| {
        parked(s, true);
        s.run("review a");
        finish(s, &tip(s), "0\n");
        wait_for_end(s, "nothing");
        let path = s.dir().join("question");
        let common = "purpose: Publish the change\nprogress: Code ready\nabout: No PR yet\nobstacle: Missing PR\nwaits: Verification needs a PR\nunsure: CI";
        let command = format!("card --goal a --commit {} question", tip(s));
        write(
            &path,
            &format!("title: Waiting for PR\n{common}\nwait_only: true\nuntil: at 2020-01-01"),
        );
        s.run(&command);
        let shown = s.run("inbox");
        assert!(
            shown.contains("free text")
                && !shown.contains("yes accepts")
                && !shown.contains("no returns"),
            "{shown}"
        );
        write(
            &path,
            &format!(
                "title: Which PR?\n{common}\noptions: Old\nNew\nyes: 2\npick: 2\ndecide: Reuse or open\nrecommend: New\nreason: Old branch deleted"
            ),
        );
        s.run(&command);
        let shown = s.run("inbox");
        assert!(
            shown.contains("option 1") && !shown.contains("yes selects"),
            "{shown}"
        );
    });
}

#[test]
fn after_a_review_of_a_parked_goal_its_card_still_takes_a_text() {
    play_on_one_terminal(|s| {
        parked(s, true);
        write_card(s, "Which pull request?");
        s.run(&format!("card --goal a --commit {} card.json", tip(s)));
        s.run("review a");
        finish(s, &tip(s), "0\n");
        wait_for_end(s, "nothing");
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("Accept it? y");
        press(&mut view, "a");
        view.wait_until_it_shows("To the agent, about");
        press(&mut view, "Later");
        press(&mut view, "\r");
        let screen = view.wait_until_it_shows("Not read yet.");
        assert!(!screen.contains("Sent back"), "{screen}");
        let inbox = s.run("inbox");
        assert!(inbox.contains("Later"), "{inbox}");
        assert_eq!(s.status("a"), "park");
    });
}

#[test]
fn n_in_inbox_sends_a_reviewed_parked_goal_back_with_the_text() {
    play_on_one_terminal(|s| {
        parked(s, true);
        s.run("review a");
        finish(s, &tip(s), "0\n");
        wait_for_end(s, "nothing");
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("Accept it? y");
        press(&mut view, "n");
        view.wait_until_it_shows("Send a back to design");
        press(&mut view, "Name it better");
        press(&mut view, "\r");
        view.wait_until_it_shows("the next round resumes it");
        let results = s.run("wait --json --timeout-min 0");
        assert!(
            results.contains("decision_applied")
                && results.contains("\"action\":\"rejected\"")
                && !results.contains("Name it better"),
            "{results}"
        );
        s.behave("a", "working");
        s.run("tick");
        s.wait_until("the worker hears it", || {
            s.step("a") == "1/2 design" && s.last_request("a").contains("Name it better")
        });
    });
}

#[test]
fn inbox_home_changes_when_accept_loads_the_settings_again() {
    play_on_one_terminal(|s| {
        parked(s, true);
        let other = s.stage.dir.join("other");
        fs::create_dir_all(&other).unwrap();
        for file in ["queue.json", ".sandbox"] {
            fs::copy(s.home().join(file), other.join(file)).unwrap();
        }
        let before = read(&other.join("queue.json"));
        s.run("review a");
        finish(s, &tip(s), "0\n");
        wait_for_end(s, "nothing");
        let (mut view, _inbox) = s.view("inbox --here");
        view.wait_until_it_shows("Accept it? y");
        press(&mut view, "y");
        view.wait_until_it_shows("as accept does?");
        write(&s.stage.stub.join("pr"), "");
        write(
            &s.home().join("pefleet.conf"),
            &format!("PEFLEET_HOME='{}'\n", other.display()),
        );
        press(&mut view, "\r");
        view.wait_until_it_shows("The queue has changed");
        assert_eq!(read(&other.join("queue.json")), before);
        assert_eq!(s.status("a"), "park");
    });
}

fn local_gate(s: &mut Scene) {
    at_gate(s, &gate_with_review());
    let mut steps = s.goal("a")["steps"].clone();
    let shipped: Value =
        serde_json::from_str(include_str!("../../../../pipelines/quick-trunk.json")).unwrap();
    // This local pipeline runs the full checks in implementation before review.
    steps[0]["checks"] = json!(["suite/ran"]);
    steps.as_array_mut().unwrap().push(shipped[3].clone());
    s.edit("a", "steps", steps);
    write_card(s, "Land locally?");
    s.run(&format!("card --goal a --commit {} card.json", tip(s)));
}

fn action_gate(s: &mut Scene) {
    local_gate(s);
    finish(s, &tip(s), "0\n");
    s.run("review a --wait");
}

#[test]
fn inbox_action_linked_approval_keeps_each_ordinary_yes_goal_only() {
    for key in ["typed", "L", "y"] {
        play_on_one_terminal(|s| {
            action_gate(s);
            let path = s.home().join("queue.json");
            let mut q: Value = serde_json::from_str(&read(&path)).unwrap();
            let url = "https://example.org/issues/1";
            q["goals"][0]["from"] = json!({"item":"x:i","url":url});
            q["taken"] =
                json!({"x:i":{"url":url,"goals":["a"],"at":1,"progress":{"generation":1}}});
            write(&path, &q.to_string());
            s.set("PEFLEET_TICK_SECS", "60");
            {
                let _daemon = waiting_daemon(s);
                let (mut view, _inbox) = s.view("inbox --here");
                view.wait_until_it_shows("Land locally?");
                if key == "typed" {
                    compose_y(&mut view);
                    press(&mut view, "\r");
                } else {
                    press(&mut view, key);
                }
                let screen = view.wait_until_it_shows(if key == "y" {
                    "Approve a at"
                } else {
                    "Land locally on main"
                });
                assert!(screen.contains("Target stays Building"), "{screen}");
                press(&mut view, if key == "typed" { "L" } else { "\r" });
                view.wait_until_it_shows(if key == "y" {
                    "The next round applies it."
                } else {
                    "Recorded for the next round"
                });
            }
            s.behave("a", "working");
            s.run("tick");
            assert_eq!(s.goal("a")["approvals"].as_array().unwrap().len(), 1);
            let q: Value = serde_json::from_str(&read(&path)).unwrap();
            assert!(q["taken"]["x:i"]["progress"]["whole"].is_null());
        });
    }
}

fn compose_y(view: &mut Pty) {
    view.wait_until_it_shows("Land locally?");
    press(view, "a");
    view.wait_until_it_shows("To the agent");
    press(view, "y");
}

fn preview_y(view: &mut Pty, s: &Scene) {
    compose_y(view);
    press(view, "\r");
    let screen = view.wait_until_it_shows("Land locally on main");
    assert!(screen.contains("Goal a, gate look"));
    assert!(screen.contains(&tip(s)));
    assert!(screen.contains("send y as text"));
    assert!(screen.contains("No push or publication"));
    assert!(!s.home().join("inbox-actions").exists());
}

#[test]
fn inbox_action_typed_y_can_still_be_sent_or_edited() {
    play_on_one_terminal(|s| {
        action_gate(s);
        let _daemon = waiting_daemon(s);
        let (mut view, _inbox) = s.narrow_inbox();
        view.wait_for(crate::common::pty::BEGIN);
        press(&mut view, "\r");
        compose_y(&mut view);
        press(&mut view, "\r");
        view.wait_until_it_shows("Enlarge the terminal");
        press(&mut view, "L");
        press(&mut view, "\x1b");
        view.wait_until_it_shows("Enter to choose");
        assert!(!s.home().join("inbox-actions").exists());
    });
    for extra in ["", "es", " ", "review", "dirty"] {
        play_on_one_terminal(|s| {
            action_gate(s);
            let _daemon = waiting_daemon(s);
            let (mut view, _inbox) = s.view("inbox");
            let mut expected = "y".to_string();
            if extra == "dirty" {
                compose_y(&mut view);
                write(&s.worktree("a").join("work.txt"), "changed");
                press(&mut view, "\r");
                view.wait_until_it_shows("Needs a clean worktree");
            } else {
                preview_y(&mut view, s);
            }
            if extra.is_empty() {
                // A pasted L must never confirm an action.
                press(&mut view, "\x1b[200~L\x1b[201~");
            } else if extra == "review" {
                s.run("review a --wait");
                view.wait_until_it_shows("The stop or evidence changed");
            } else if matches!(extra, "es" | " ") {
                press(&mut view, "\x1b");
                view.wait_until_it_shows("Enter to choose");
                press(&mut view, extra);
                expected.push_str(extra.trim());
            }
            press(&mut view, "\r");
            view.wait_until_it_shows("Not read yet.");
            let taken: Value = serde_json::from_str(&s.run("card --take --goal a")).unwrap();
            assert_eq!(taken["text"], expected);
            assert_eq!(s.status("a"), "gate");
            assert!(!s.home().join("inbox-actions").exists());
        });
    }
}

#[test]
fn inbox_action_typed_y_explains_missing_review() {
    play_on_one_terminal(|s| {
        action_gate(s);
        let (mut view, _inbox) = s.view("inbox");
        let screen = view.wait_until_it_shows("Land locally?");
        assert!(!screen.contains("L approves local landing"));
        press(&mut view, "L");
        compose_y(&mut view);
        view.wait_until_it_shows("Start the daemon for local landing");
        press(&mut view, "\r");
        view.wait_until_it_shows("Not read yet.");
        assert!(s.run("card --take --goal a").contains("\"y\""));
    });
    play_on_one_terminal(|s| {
        local_gate(s);
        let _daemon = waiting_daemon(s);
        let (mut view, _inbox) = s.view("inbox");
        compose_y(&mut view);
        view.wait_until_it_shows("Review the whole change");
        press(&mut view, "\r");
        view.wait_until_it_shows("Not read yet.");
        assert!(s.run("card --take --goal a").contains("\"y\""));
    });
}

fn choose_action(s: &mut Scene, key: &str, question: &str) {
    s.set("PEFLEET_TICK_SECS", "60");
    let _daemon = waiting_daemon(s);
    let (mut view, _inbox) = s.view("inbox");
    view.wait_until_it_shows("Land locally?");
    if key == "typed" {
        preview_y(&mut view, s);
        press(&mut view, "L");
    } else {
        press(&mut view, key);
        view.wait_until_it_shows(question);
        press(&mut view, "\r");
    }
    view.wait_until_it_shows("Recorded for the next round");
}

#[test]
fn inbox_action_retries_once_even_if_a_round_lost_its_result() {
    play_on_one_terminal(|s| {
        parked(s, true);
        let mut steps = s.goal("a")["steps"].clone();
        let shipped: Value =
            serde_json::from_str(include_str!("../../../../pipelines/quick-trunk.json")).unwrap();
        steps[1] = shipped[1].clone();
        s.edit("a", "steps", steps);
        write_card(s, "Land locally?");
        s.run(&format!("card --goal a --commit {} card.json", tip(s)));
        let test = s.stage.stub.join("failed-test");
        script(&test, "#!/bin/sh\nexit 9");
        s.set("PEFLEET_INBOX_TEST", test.to_str().unwrap());
        choose_action(s, "T", "Retry once");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        assert!(s.run("inbox").contains("Test failed (exit 9)"));
    });
    play_on_one_terminal(|s| {
        action_gate(s);
        let test = s.stage.stub.join("one-test");
        script(&test, "#!/bin/sh\necho \"$1\" >> \"$STUB/runs\"");
        s.set("PEFLEET_INBOX_TEST", test.to_str().unwrap());
        choose_action(s, "T", "Retry once");
        let dir = s.home().join("inbox-actions");
        let pending = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        let original = read(&pending);
        s.forget("PEFLEET_TICK_SECS");
        {
            let _daemon = s.daemon();
            s.wait_until("retry reported", || {
                pending.with_extension("test.result").exists() && !pending.exists()
            });
        }
        assert!(s.run("inbox").contains("Test passed"));
        // Recovery must acknowledge the reservation even if the test changed files.
        write(&s.goal_dir("a").join("design.md"), "another plan");
        fs::rename(
            pending.with_extension("test.result"),
            pending.with_extension("lost"),
        )
        .unwrap();
        write(&pending, &original);
        s.run("tick");
        assert!(s.run("inbox").contains("Result unknown"));
        assert_eq!(read(&s.stage.stub.join("runs")), format!("{}\n", tip(s)));
        assert_eq!(s.status("a"), "gate");
        assert!(
            s.goal("a")["approvals"]
                .as_array()
                .is_none_or(Vec::is_empty)
        );
    });
}

#[test]
fn inbox_action_applies_the_reviewed_gate_once_across_restart() {
    for key in ["typed", "L"] {
        crate::scene::play_with_fake_clock(|s| {
            action_gate(s);
            choose_action(s, key, "Land locally on main");
            s.ahead(30);
            let before: Value = serde_json::from_str(&s.run("insights --json")).unwrap();
            assert_eq!(
                before["cards"]["action"]["outstanding"]["apply"]["count"], 1,
                "{before}"
            );
            let dir = s.home().join("inbox-actions");
            let pending = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
            let original = read(&pending);
            s.behave("a", "working");
            s.forget("PEFLEET_TICK_SECS");
            {
                let _daemon = s.daemon();
                s.wait_until("approval reported", || {
                    pending.with_extension("land.result").exists() && !pending.exists()
                });
            }
            fs::rename(
                pending.with_extension("land.result"),
                pending.with_extension("lost"),
            )
            .unwrap();
            write(&pending, &original);
            s.run("tick");
            let goal = s.goal("a");
            assert_eq!(goal["approvals"].as_array().unwrap().len(), 1);
            assert_eq!(goal["approvals"][0]["reviewed"]["commit"], tip(s));
            assert!(s.run("inbox").contains("Local landing approved"));
            s.ahead(45);
            let after: Value = serde_json::from_str(&s.run("insights --json")).unwrap();
            let a = &after["cards"]["action"];
            assert_eq!(a["applied"]["inbox"], 1, "{a}");
            assert!(
                a["saved_to_applied"]["spread"]["median_secs"]
                    .as_i64()
                    .unwrap()
                    >= 30
            );
        });
    }
}

#[test]
fn inbox_action_refuses_a_correction_or_changed_scope() {
    for changed in ["answer", "scope", "commit", "review", "stop", "test"] {
        play_on_one_terminal(|s| {
            action_gate(s);
            if changed == "scope" {
                // Only the older form allows adding push, so the changed pipeline
                // remains valid and it is the action that has to refuse it.
                stored_land(s);
            }
            let test = s.stage.stub.join("test");
            if changed == "test" {
                script(&test, "#!/bin/sh\nexit 0");
                s.set("PEFLEET_INBOX_TEST", test.to_str().unwrap());
                choose_action(s, "T", "Retry once");
            } else {
                choose_action(s, "typed", "Land locally on main");
            }
            if changed == "answer" {
                let (mut view, _inbox) = s.view("inbox");
                view.wait_until_it_shows("Land locally?");
                press(&mut view, "a");
                view.wait_until_it_shows("To the agent");
                press(&mut view, "Wait");
                press(&mut view, "\r");
                view.wait_until_it_shows("Not read yet.");
            } else if changed == "stop" {
                s.edit(
                    "a",
                    "gate_since",
                    json!(s.goal("a")["gate_since"].as_i64().unwrap() + 1),
                );
            } else if changed == "commit" {
                s.git("-C ../repo.worktrees/a commit -q --allow-empty -m later");
            } else if changed == "review" {
                s.run("review a --wait");
            } else if changed == "test" {
                script(&test, "#!/bin/sh\ntouch \"$STUB/unapproved\"");
            } else {
                let mut steps = s.goal("a")["steps"].clone();
                steps[2]["push"] = true.into();
                s.edit("a", "steps", steps);
            }
            s.run("tick");
            assert_eq!(s.status("a"), "gate");
            assert!(
                s.goal("a")["approvals"]
                    .as_array()
                    .is_none_or(Vec::is_empty)
            );
            assert!(s.run("inbox").contains("Action refused"));
            assert!(!s.stage.stub.join("unapproved").exists());
            if changed == "answer" {
                assert!(s.run("card --take --goal a").contains("Wait"));
            }
        });
    }
}

fn merge_base_into_review(s: &Scene, resolution: bool) {
    let file = if resolution { "work.txt" } else { "base.txt" };
    write(&s.dir().join(file), "from main\n");
    s.git(&format!("add {file}"));
    s.git("commit -qm base");
    if resolution {
        s.run_script("git -C ../repo.worktrees/a merge main || test -f \"$(git -C ../repo.worktrees/a rev-parse --absolute-git-dir)/MERGE_HEAD\"", &[]);
        write(&s.worktree("a").join(file), "resolved\n");
        s.git("-C ../repo.worktrees/a commit -qam resolved");
    } else {
        s.git("-C ../repo.worktrees/a merge -q --no-edit main");
    }
}

#[test]
fn moved_review_warns_before_finishing_and_needs_a_new_yes() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_WATCH_SECS", "0");
        s.extension("merge", "exit 0\n");
        let mut gate = gate_with_review();
        gate["watch"] = json!(["merge"]);
        at_gate(s, &gate);
        let old = tip(s);
        let (_output, _waiting) = s.view("review a --wait");
        s.wait_until("the tool opens", || s.stage.stub.join("shown.log").exists());
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("http://localhost:5");
        s.behave("a", "working");
        s.extension("merge", "printf 'merge:1\\nMerge main\\n'; exit 10\n");
        s.run("tick");
        assert!(s.goal("a")["errand"]["sent_at"].is_number(), "{}", s.log());
        merge_base_into_review(s, false);
        let new = tip(s);
        view.wait_until_it_shows("Review out of date");
        s.wait_until("the waiting command warns too", || {
            read(&s.stage.stub.join("review a --wait.said")).contains(&new)
        });
        assert!(is_alive(s, &shown(s)[0]));
        s.extension("merge", "exit 0\n");
        s.finish("a");
        s.run("tick");
        finish(s, &old, "0\n");
        wait_for_end(s, "nothing");
        s.refused("approve a");
        let _daemon = waiting_daemon(s);
        view.wait_until_it_shows("y compares");
        press(&mut view, "y");
        view.wait_until_it_shows("base.txt");
        press(&mut view, "\x1b");
        view.wait_until_it_shows("y compares");
        assert_eq!(records(s).len(), 1);
        press(&mut view, "y");
        view.wait_until_it_shows("Finish review");
        press(&mut view, "\r");
        view.wait_until_it_shows("Approve it? y");
        assert_eq!((shown(s).len(), verdicts(s)), (1, 0));
        assert_eq!(s.status("a"), "gate");
        press(&mut view, "y");
        view.wait_until_it_shows("Approve it at");
        press(&mut view, "\r");
        s.wait_until("the new commit is approved", || s.status("a") == "done");
        assert_eq!(
            s.goal("a")["approvals"][0]["reviewed"],
            json!({"tool":"inbox","commit":new})
        );
    });
}

#[test]
fn moved_review_shows_resolution_edits_without_counting_them() {
    play_on_one_terminal(|s| {
        at_gate(s, &gate_with_review());
        let old = tip(s);
        s.run("review a");
        merge_base_into_review(s, true);
        finish(s, &old, "0\n");
        wait_for_end(s, "nothing");
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("y compares");
        press(&mut view, "y");
        view.wait_until_it_shows("Changed: work.txt");
        press(&mut view, "\r");
        s.refused("approve a");
        assert_eq!((records(s).len(), verdicts(s)), (1, 0));
    });
}

#[test]
fn moved_review_rechecks_the_head_at_confirmation_and_at_approval() {
    play_on_one_terminal(|s| {
        at_gate(s, &gate_with_review());
        finish(s, &tip(s), "0\n");
        s.run("review a --wait");
        merge_base_into_review(s, false);
        let merged = tip(s);
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("y compares");
        press(&mut view, "y");
        view.wait_until_it_shows("Finish review");
        s.git("-C ../repo.worktrees/a commit -q --allow-empty -m later");
        press(&mut view, "\r");
        view.wait_until_it_shows("Nothing recorded");
        assert_eq!((records(s).len(), verdicts(s)), (1, 0));
        s.git(&format!("-C ../repo.worktrees/a reset --hard {merged}"));
        let (mut fresh, _other) = s.view("inbox");
        fresh.wait_until_it_shows("y compares");
        press(&mut fresh, "y");
        fresh.wait_until_it_shows("Finish review");
        press(&mut fresh, "\r");
        fresh.wait_until_it_shows("Approve it? y");
        s.git("-C ../repo.worktrees/a commit -q --allow-empty -m later");
        s.refused("approve a");
        assert_eq!(s.status("a"), "gate");
    });
}

#[test]
fn moved_review_requires_the_local_target_and_compares_file_modes() {
    play_on_one_terminal(|s| {
        at_gate(s, &gate_with_review());
        finish(s, &tip(s), "0\n");
        s.run("review a --wait");
        merge_base_into_review(s, false);
        s.git("-C ../repo.worktrees/a update-index --chmod=+x work.txt");
        s.git("-C ../repo.worktrees/a commit --amend -q --no-edit");
        let target = s.tip("main");
        s.git("reset -q --hard main~1");
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("y compares");
        press(&mut view, "y");
        view.wait_until_it_shows("Cannot verify a direct merge");
        s.git(&format!("reset -q --hard {}", target.trim()));
        s.extension("split/parts", "exit 1\n");
        press(&mut view, "y");
        view.wait_until_it_shows("split/parts does not say");
        s.extension("split/parts", "exit 0\n");
        press(&mut view, "y");
        view.wait_until_it_shows("Changed: work.txt");
        press(&mut view, "\r");
        s.refused("approve a");
        assert_eq!(records(s).len(), 1);
    });
}

#[test]
fn moved_review_cannot_supply_the_commit_missing_from_a_verdict() {
    play_on_one_terminal(|s| {
        at_gate(s, &gate_with_review());
        finish(s, &tip(s), "0\n");
        s.run("review a --wait");
        let gate: Value = serde_json::from_str(&s.run("gates")).unwrap();
        let approve = json!({"goal":"a","gate":"look","since":gate["since"],"verdict":"approve","source":"other"});
        let dir = s.home().join("verdicts");
        fs::create_dir_all(&dir).unwrap();
        merge_base_into_review(s, false);
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("y compares");
        press(&mut view, "y");
        view.wait_until_it_shows("Finish review");
        write(&dir.join("other.json"), &approve.to_string());
        press(&mut view, "\r");
        view.wait_until_it_shows("Nothing recorded");
        assert_eq!(records(s).len(), 1);
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        press(&mut view, "y");
        view.wait_until_it_shows("Finish review");
        press(&mut view, "\r");
        view.wait_until_it_shows("Approve it? y");
        write(&dir.join("later.json"), &approve.to_string());
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        s.run("approve a");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn crit_answers_move_with_rework_without_approving_the_gate() {
    play_on_one_terminal(|s| {
        with_crit(s);
        write(&s.worktree("a").join("stable"), "same");
        s.git("-C ../repo.worktrees/a add stable");
        s.git("-C ../repo.worktrees/a commit -qm stable");
        let stub = &s.stage.stub;
        write(
            &stub.join("crit-config.json"),
            &json!({"output":stub}).to_string(),
        );
        write(
            &stub.join("crit-initial"),
            &json!({"files":{"work.txt":{"comments":[
            {"id":"c_abc","body":"Why?","start_line":1,"end_line":1,"side":"new"}]},
            "stable":{"comments":[{"id":"c_def","body":"Why here?","start_line":1,"end_line":1}]}},
            "viewed_files":{"work.txt":{"viewed":true},"stable":{"viewed":true}}})
            .to_string(),
        );
        script(
            &stub.join("crit-person"),
            r#"
for i in {1..200}; do [ -s "$PEFLEET_SHOW_ADDRESS" ] && break; sleep .02; done
cp "$REVIEW" "$STUB/opened"
echo finish"#,
        );
        s.run("review a --wait");
        let first: Value = serde_json::from_str(&read(&stub.join("opened"))).unwrap();
        let source = read(&stub.join("crit-path"));
        let out = fs::read_dir(s.home().join("reviews/a"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|dir| dir.is_dir())
            .unwrap()
            .join("out");
        let feedback = read(&out);
        assert!(!feedback.is_empty(), "{}", read(&out.with_file_name("err")));
        let round = feedback
            .lines()
            .find_map(|l| l.strip_prefix("crit round "))
            .expect(&feedback);
        let from = first["cli_args"][0]
            .as_str()
            .unwrap()
            .strip_prefix("range:")
            .unwrap()
            .split_once("..")
            .unwrap()
            .0;
        write(&s.worktree("a").join("work.txt"), "changed");
        s.git("-C ../repo.worktrees/a commit -qam fix");
        write(
            &s.home().join("goals/a/crit-answers.json"),
            &json!({"version":1,"round":round,"from":from,"to":tip(s),
            "answers":[{"key":"1","body":"Because."},{"key":"2","body":"Here."}]})
            .to_string(),
        );
        s.run("review a --wait");
        let seen: Value = serde_json::from_str(&read(&stub.join("opened"))).unwrap();
        let question = &seen["review_comments"][0];
        assert!(
            question["body"]
                .as_str()
                .is_some_and(|s| s.contains("work.txt")),
            "{seen}"
        );
        assert_eq!(question["replies"][0]["body"], "Because.");
        assert!(seen["viewed_files"]["work.txt"].is_null());
        assert_eq!(seen["viewed_files"]["stable"]["viewed"], true);
        let unchanged = &seen["files"]["stable"]["comments"][0];
        assert_eq!(unchanged["id"], "c_def");
        assert_eq!(unchanged["replies"][0]["body"], "Here.");
        assert_eq!(
            serde_json::from_str::<Value>(&read(source.trim().as_ref())).unwrap(),
            first
        );
        assert_eq!(records(s).last().unwrap()["ended"]["how"], "nothing");
        assert_eq!(s.status("a"), "gate");
    });
}

fn stored_land(s: &Scene) {
    let mut steps = s.goal("a")["steps"].clone();
    steps[2].as_object_mut().unwrap().remove("repair_to");
    s.edit("a", "steps", steps);
}

#[test]
fn inbox_action_preserves_stored_land_without_a_repair_route() {
    play_on_one_terminal(|s| {
        action_gate(s);
        stored_land(s);
        choose_action(s, "L", "Land locally on main");
        s.behave("a", "working");
        s.run("tick");
        assert!(s.step("a").ends_with("land"));
        assert!(!s.last_request("a").contains("PEFLEET_REPAIR"));
    });
}
