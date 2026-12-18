//! `github/comments`, `github/answers` and `github/proposal`: comments on a pull request become proposals of the worker,
//! the person decides about each in a card, and pefleet answers on GitHub. The cards are `tests/fake-cards`, and
//! `crates/pefleet/tests/outside/comments.rs` keeps that one honest.

use std::cell::Cell;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::open_comments::{PEOPLE, opinion_of, reviewed, says_on, seen, thread, who};
use crate::scene::{Goal, Said};

const COMMENTS: &str = "github/comments";
const ANSWERS: &str = "github/answers";

fn now() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    now.as_secs() as i64
}

/// A time as GitHub writes it
fn date(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    // From the days since 1970 to the date, as in "civil_from_days" of Howard Hinnant
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let (hour, minute, second) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn read(path: &PathBuf) -> Value {
    let text = fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_slice(&text).unwrap()
}

fn write(path: &PathBuf, value: &Value) {
    fs::write(path, serde_json::to_string_pretty(value).unwrap() + "\n").unwrap();
}

/// What a worker proposes for a thread, changed by `edit`
fn proposal_for(id: &str, edit: impl FnOnce(&mut Value)) -> Value {
    let mut proposal = json!({
        "id": id, "do": "change", "why": "It is right.", "change": "Rename it in one.txt, 2 lines.",
        "replies": {"change": "Renamed.", "answer": "It stays."}, "unsure": "Nothing.",
    });
    edit(&mut proposal);
    proposal
}

fn as_it_is(_: &mut Value) {}

/// The goal a, with pull requests on GitHub that people comment on
struct Talk {
    goal: Goal,
    /// The commit of the branch when the pull request was made
    head: String,
    /// How many answers the person has given, so that each is later than the one before
    clock: Cell<i64>,
}

impl Talk {
    /// The goal a with two commits, and with what `run_ext` in `tests/extensions.sh` gives an extension
    fn goal() -> Self {
        let mut goal = Goal::new();
        let home = goal.path("home");
        fs::create_dir(&home).unwrap();
        goal.set.push(("PEFLEET_HOME", home.display().to_string()));
        goal.set
            .push(("PEFLEET_GITHUB_COMMENT_PEOPLE", PEOPLE.into()));
        goal.set
            .push(("PEFLEET_GITHUB_COMMENT_ROUNDS", "10".into()));
        let head = goal.tip("pefleet/a");
        Talk {
            goal,
            head,
            clock: Cell::new(0),
        }
    }

    /// The goal a with the pull request 12, on which nobody has written yet. ada is who asks, alice and bob are listed, eve
    /// is not.
    fn commented() -> Self {
        Talk::commented_with(Talk::goal())
    }

    fn commented_with(talk: Talk) -> Self {
        talk.goal.pull("pefleet/a", 12, "OPEN");
        let none = json!({"threads": [], "reviews": [], "comments": []});
        talk.goal.change_pull(12, "talk", none);
        talk.goal.write_prs();
        talk
    }

    /// alice wants something in the thread T1, and there is a proposal, changed by `edit`.
    fn proposed(edit: impl FnOnce(&mut Value)) -> Self {
        Talk::proposed_with(Talk::goal(), edit)
    }

    /// Set a variable for the extensions, or take it away with `None`
    fn set(&mut self, name: &'static str, value: Option<&str>) {
        self.goal.set.retain(|(known, _)| *known != name);
        if let Some(value) = value {
            self.goal.set.push((name, value.into()));
        }
    }

    fn errand(&mut self, key: &str) {
        self.set("PEFLEET_ERRAND_KEY", Some(key));
    }

    fn home(&self, name: &str) -> PathBuf {
        self.goal.path("home").join(name)
    }

    #[track_caller]
    fn comments(&self) -> Said {
        let said = self.goal.run(COMMENTS);
        assert!(!said.out.contains("SECRET"), "{}", said.out);
        said
    }

    #[track_caller]
    fn answers(&self) -> Said {
        self.goal.run(ANSWERS)
    }

    /// Change what pull request 12 says on GitHub.
    fn talk(&self, edit: impl FnOnce(&mut Value)) {
        self.talk_of(12, edit);
    }

    fn talk_of(&self, number: u32, edit: impl FnOnce(&mut Value)) {
        self.goal.edit_pull(number, |pull| {
            if pull["talk"].is_null() {
                pull["talk"] = json!({});
            }
            edit(&mut pull["talk"]);
        });
    }

    /// Add threads to pull request 12.
    fn threads(&self, threads: &[Value]) {
        self.talk(|talk| match talk.get_mut("threads") {
            Some(Value::Array(all)) => all.extend(threads.iter().cloned()),
            _ => talk["threads"] = json!(threads),
        });
    }

    /// Add a comment to the thread with this index.
    fn writes_in(&self, index: usize, comment: Value) {
        self.talk(|talk| {
            let comments = talk["threads"][index]["comments"].as_array_mut().unwrap();
            comments.push(comment);
        });
    }

    fn reviewed(&self, id: &str, login: &str, body: &str, state: &str) {
        reviewed(&self.goal, id, login, body, state);
    }

    /// The name of the only card, or of the one about this thread
    #[track_caller]
    fn card_of(&self, thread: Option<&str>) -> String {
        let dir = self.home("proposals");
        let files = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path());
        let mut files: Vec<PathBuf> = files.collect();
        files.retain(|file| {
            let name = file.file_name().unwrap().to_string_lossy();
            name.starts_with("pr") && name.ends_with(".json")
        });
        files.sort();
        for file in files {
            if thread.is_none_or(|id| read(&file)["thread"]["id"] == id) {
                let name = file.file_stem().unwrap().to_string_lossy();
                return name.into();
            }
        }
        panic!("no card about {thread:?}");
    }

    fn card_file(&self, thread: Option<&str>) -> PathBuf {
        let name = self.card_of(thread);
        self.goal.stub(&format!("cards/{name}.json"))
    }

    /// What the stand-in for pefleet knows about the card
    #[track_caller]
    fn on_card(&self, thread: Option<&str>) -> Value {
        read(&self.card_file(thread))
    }

    /// What is kept about the card
    #[track_caller]
    fn kept(&self, thread: Option<&str>) -> Value {
        read(&self.kept_file(thread))
    }

    fn kept_file(&self, thread: Option<&str>) -> PathBuf {
        let name = self.card_of(thread);
        self.home(&format!("proposals/{name}.json"))
    }

    fn edit_kept(&self, thread: Option<&str>, edit: impl FnOnce(&mut Value)) {
        let file = self.kept_file(thread);
        let mut kept = read(&file);
        edit(&mut kept);
        write(&file, &kept);
    }

    /// The person answers: an option, or else a text. `ago` is how many seconds ago.
    fn answer(&self, said: &str, thread: Option<&str>, ago: i64) {
        let file = self.card_file(thread);
        self.clock.set(self.clock.get() + 1);
        let mut card = read(&file);
        let answer = match said {
            "1" | "2" | "3" => {
                json!({"answer": "option", "option": said.parse::<u32>().unwrap(), "text": ""})
            }
            _ => json!({"answer": "text", "option": null, "text": said}),
        };
        let mut answer = answer.as_object().unwrap().clone();
        answer.insert("at".into(), json!(now() - ago + self.clock.get()));
        answer.insert("taken_at".into(), Value::Null);
        card["answers"]
            .as_array_mut()
            .unwrap()
            .push(Value::Object(answer));
        write(&file, &card);
    }

    /// What the worker writes into a file of the state of the goal
    fn entries(&self, file: &str, entries: &[Value]) {
        let text = json!({"threads": entries}).to_string();
        fs::write(self.goal.state(file), text).unwrap();
    }

    /// The watcher sends an errand that proposes, and the worker writes these proposals.
    #[track_caller]
    fn proposes(&mut self, entries: &[Value]) {
        let said = self.comments().answers(10, "comments-propose:");
        self.errand(said.key());
        self.entries("pr-proposals.json", entries);
        let said = self.answers().answers(0, "");
        assert_eq!(said.out, "");
        self.errand("");
    }

    /// The same for an errand that carries out, with what is to be in pr-done.json. Commits on the branch get to GitHub.
    #[track_caller]
    fn carries_out(&mut self, entries: &[Value]) -> Said {
        let said = self.comments().answers(10, "comments-do:");
        self.errand(said.key());
        self.push();
        self.entries("pr-done.json", entries);
        self.answers()
    }

    /// GitHub has what the branch of the goal has now.
    fn push(&self) {
        let head = self.goal.tip("pefleet/a");
        self.goal.change_pull(12, "headRefOid", json!(head));
    }

    /// A commit on the branch of the goal
    fn fixes(&self, subject: &str) -> String {
        let commit = ["commit", "-q", "--allow-empty", "-m", subject];
        self.goal.git_in("a", &commit);
        self.goal.tip("pefleet/a")
    }

    /// What was changed on GitHub, in the order of the mutations
    fn changes(&self) -> String {
        let log = fs::read_to_string(self.goal.stub("gh-changes.log")).unwrap_or_default();
        let changes = log
            .lines()
            .map(|line| line.strip_prefix("mutation ").unwrap_or(line));
        changes.collect::<Vec<_>>().join(" ")
    }

    #[track_caller]
    fn changed(&self, expected: &str) {
        assert_eq!(self.changes(), expected, "what changed on GitHub");
    }

    /// The texts that were posted on GitHub
    fn posted(&self) -> String {
        let input = self.gh_input();
        let posted = input.lines().filter_map(|line| {
            let input: Value = serde_json::from_str(line).unwrap();
            input["variables"]["body"].as_str().map(String::from)
        });
        posted.collect::<Vec<_>>().join("\n")
    }

    fn gh_input(&self) -> String {
        fs::read_to_string(self.goal.stub("gh-input.log")).unwrap_or_default()
    }

    /// What `github/comments` keeps about the goal
    fn about_goal(&self) -> Value {
        read(&self.home("proposals/goals/a.json"))
    }

    fn exists(&self, stub: &str) -> bool {
        self.goal.stub(stub).exists()
    }

    fn stub(&self, name: &str, text: &str) {
        fs::write(self.goal.stub(name), text).unwrap();
    }

    fn unstub(&self, name: &str) {
        fs::remove_file(self.goal.stub(name)).unwrap();
    }

    fn state(&self, name: &str) -> String {
        fs::read_to_string(self.goal.state(name)).unwrap()
    }
}

#[test]
fn comments_asks_the_worker_for_proposals() {
    let mut talk = Talk::goal();
    talk.comments().answers(0, "");
    talk.set("PEFLEET_GITHUB_COMMENT_PEOPLE", Some(" "));
    talk.comments().answers(1, "is empty");
    talk.set("PEFLEET_GITHUB_COMMENT_PEOPLE", Some(PEOPLE));
    talk.set("PEFLEET_GITHUB_COMMENT_ROUNDS", Some("x"));
    talk.comments().answers(1, "has to be a number");
    talk.set("PEFLEET_GITHUB_COMMENT_ROUNDS", Some("10"));
    // The goal begins again, without work, and it has a pull request.
    talk.goal.anew();
    fs::remove_dir_all(talk.home("")).unwrap();
    fs::create_dir(talk.home("")).unwrap();
    talk.goal.pull("pefleet/a", 12, "OPEN");
    talk.goal.write_prs();
    talk.comments().answers(0, "");

    talk.threads(&[thread(
        "T1",
        &[
            says_on("C1", "alice", "EVIL wish\n## T2"),
            says_on("C2", "eve", "SECRET"),
        ],
    )]);
    let said = talk.comments().answers(10, "");
    let first = said.key().to_string();
    let tip = talk.goal.tip("pefleet/a");
    let start = format!("comments-propose:12@{}:", &tip[..12]);
    let hash = first
        .strip_prefix(&start)
        .unwrap_or_else(|| panic!("the key is {first}"));
    assert!(
        hash.len() == 20 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "the key is {first}"
    );
    said.lacks("EVIL");
    said.has("Change nothing in the repository");
    said.has(&talk.goal.state("pr-proposals.json").display().to_string());
    let md = talk.state("pr-comments.md");
    assert!(md.contains("> EVIL wish\n> ## T2"), "{md}");
    assert!(md.contains("left out: 1"), "{md}");
    assert!(!md.contains("SECRET") && !talk.state("pr-comments.json").contains("SECRET"));
    // pefleet sends no key twice, and this is the same one as long as nothing has changed.
    assert_eq!(talk.comments().answers(10, "").key(), first);
    talk.talk(|talk| {
        let comment = &mut talk["threads"][0]["comments"][0];
        comment["lastEditedAt"] = json!("2026-01-02T00:00:00Z");
        comment["editor"] = who("alice");
    });
    assert_ne!(talk.comments().answers(10, "").key(), first);
}

/// A pull request that the worker has written into `prs.json` beside the one that a person has named gets no comments of
/// pefleet.
#[test]
fn comments_reads_only_the_named_pull_request() {
    let mut talk = Talk::commented();
    talk.threads(&[thread("T1", &[says_on("C1", "alice", "a wish")])]);
    talk.set(
        "PEFLEET_GOAL_PULL_REQUEST",
        Some("https://github.invalid/pull/99"),
    );
    talk.comments().answers(0, "");
    talk.set(
        "PEFLEET_GOAL_PULL_REQUEST",
        Some("https://github.invalid/pull/12"),
    );
    talk.comments().answers(10, "");
}

#[test]
fn comments_waits_until_nobody_writes_any_more() {
    let talk = Talk::commented();
    let mut recent = says_on("C2", "alice", "b");
    recent["createdAt"] = json!(date(now() - 100));
    talk.threads(&[
        thread("T1", &[says_on("C1", "alice", "a")]),
        thread("T2", &[recent]),
    ]);
    talk.comments().answers(30, "still writing on #12");
}

#[test]
fn comments_gives_an_errand_at_most_ten_threads() {
    let talk = Talk::commented();
    for n in 1..=11 {
        let mut comment = says_on(&format!("K{n}"), "alice", "a");
        comment["createdAt"] = json!(format!("2026-01-{}T00:00:00Z", 30 - n));
        talk.talk(|talk| talk["comments"].as_array_mut().unwrap().push(comment));
    }
    talk.comments().answers(10, "");
    let ids: Value = serde_json::from_str(&talk.state("pr-comments.json")).unwrap();
    assert_eq!(ids["threads"].as_array().unwrap().len(), 10);
    assert_eq!(ids["threads"][0]["id"], "K11");
    assert!(!talk.state("pr-comments.json").contains("\"K1\""));
}

#[test]
fn comments_compares_the_branch_before_an_errand() {
    let talk = Talk::commented();
    talk.threads(&[thread("T1", &[says_on("C1", "alice", "a")])]);
    talk.fixes("fix");
    talk.comments()
        .answers(20, "has commits that are not on #12");
    // The worker can fetch what is missing.
    talk.goal
        .change_pull(12, "headRefOid", json!("f".repeat(40)));
    talk.comments().answers(10, "comments-propose:");
}

#[test]
fn comments_stops_after_some_rounds() {
    let mut talk = Talk::goal();
    talk.set("PEFLEET_GITHUB_COMMENT_ROUNDS", Some("1"));
    let mut talk = Talk::proposed_with(talk, as_it_is);
    talk.answer("3", None, 0);
    talk.comments().answers(0, "");
    talk.threads(&[thread("T2", &[says_on("C2", "alice", "a")])]);
    talk.comments().answers(20, "1 rounds of comments on #12");
    // A goal with the same ID that begins later has its own.
    let tip = talk.goal.tip("pefleet/a");
    talk.set("PEFLEET_GOAL_BASE", Some(&tip));
    talk.comments().answers(10, "comments-propose:");
}

impl Talk {
    /// `proposed` for a goal that is set up already
    fn proposed_with(talk: Talk, edit: impl FnOnce(&mut Value)) -> Self {
        let mut talk = Talk::commented_with(talk);
        talk.reviewed("R1", "alice", "", "COMMENTED");
        talk.threads(&[thread("T1", &[says_on("C1", "alice", "EVIL wish")])]);
        talk.proposes(&[proposal_for("T1", edit)]);
        talk
    }
}

#[test]
fn comments_when_github_does_not_answer() {
    let talk = Talk::proposed(as_it_is);
    talk.answer("2", None, 0);
    talk.stub("gh-down", "");
    talk.comments().answers(30, "cannot ask GitHub");
    assert_eq!(talk.on_card(None)["answers"][0]["taken_at"], Value::Null);
}

#[test]
fn answers_makes_a_card_of_a_proposal() {
    let mut talk = Talk::commented();
    talk.reviewed("R1", "alice", "", "COMMENTED");
    talk.threads(&[thread("T1", &[says_on("C1", "alice", "EVIL wish")])]);
    talk.errand("ci:1");
    talk.answers().answers(0, "");
    talk.errand("");
    talk.proposes(&[proposal_for("T1", as_it_is)]);
    let card = talk.on_card(None);
    assert_eq!(
        card["card"]["title"],
        "Follow the proposal for alice on #12?"
    );
    assert_eq!(card["card"]["yes"], 1);
    assert_eq!(
        (&card["to"], &card["with"]),
        (&json!("github/comments"), &json!("a"))
    );
    let options: Vec<&str> = card["card"]["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| one.as_str().unwrap())
        .collect();
    assert_eq!(
        options.join("|"),
        "Change it, post the reply, ask alice again|Change nothing, post the other reply|Leave it alone: no change, no reply"
    );
    let text = |key: &str| card["card"][key].as_str().unwrap().to_string();
    assert!(text("about").contains("EVIL wish") && text("about").contains("(one.txt, line 1)"));
    assert!(text("decide").contains("> Renamed.") && text("decide").contains("> It stays."));
    assert!(text("recommend").contains("2 lines"));
    let said = talk.comments().answers(20, "");
    assert_eq!(
        said.out,
        "1 proposal for comments on #12 waits in pefleet inbox\n"
    );
    talk.changed("");
    talk.threads(&[thread("T2", &[says_on("C2", "alice", "b")])]);
    talk.proposes(&[proposal_for("T2", as_it_is)]);
    talk.comments()
        .answers(20, "2 proposals for comments on #12 wait");
}

#[test]
fn answers_offers_only_what_the_worker_has_written() {
    let mut talk = Talk::commented();
    type Case = (fn(&mut Value), &'static str, &'static str);
    let cases: [Case; 5] = [
        (
            |p| {
                p["replies"].as_object_mut().unwrap().remove("answer");
            },
            "Change it, post the reply;Leave it alone: no change, no reply",
            "change leave",
        ),
        (
            |p| p["do"] = json!("answer"),
            "Post the reply, change nothing;Change it, post the other reply;Leave it alone: no change, no reply",
            "answer change leave",
        ),
        (
            |p| {
                p["do"] = json!("answer");
                p.as_object_mut().unwrap().remove("change");
            },
            "Post the reply, change nothing;Leave it alone: no change, no reply",
            "answer leave",
        ),
        (
            |p| p["do"] = json!("leave"),
            "Leave it alone: no change, no reply;Post the reply;Change it, post the other reply",
            "leave answer change",
        ),
        (
            |p| {
                p["do"] = json!("leave");
                p.as_object_mut().unwrap().remove("change");
                p.as_object_mut().unwrap().remove("replies");
            },
            "Leave it alone: no change, no reply;Look at it again and propose something else",
            "leave again",
        ),
    ];
    for (n, (edit, wanted, actions)) in cases.into_iter().enumerate() {
        let n = n + 1;
        let id = format!("T{n}");
        talk.threads(&[thread(&id, &[says_on(&format!("C{n}"), "bob", "a")])]);
        talk.proposes(&[proposal_for(&id, edit)]);
        let card = talk.on_card(Some(&id));
        let options = card["card"]["options"].as_array().unwrap().iter();
        let options: Vec<&str> = options.map(|one| one.as_str().unwrap()).collect();
        assert_eq!(options.join(";"), wanted, "{id}");
        let kept = talk.kept(Some(&id));
        let kept = kept["actions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| one.as_str().unwrap());
        assert_eq!(kept.collect::<Vec<_>>().join(" "), actions, "{id}");
    }
}

#[test]
fn answers_refuses_what_is_not_complete() {
    let mut talk = Talk::commented();
    talk.threads(&[thread("T1", &[says_on("C1", "alice", "a")])]);
    let key = talk.comments().answers(10, "").key().to_string();
    talk.errand(&key);
    talk.answers().answers(10, "pr-proposals.json has to be");
    talk.entries("pr-proposals.json", &[]);
    talk.answers().answers(10, "T1: there has to be one entry");
    talk.entries(
        "pr-proposals.json",
        &[proposal_for("T1", as_it_is), proposal_for("EVIL", as_it_is)],
    );
    talk.answers()
        .answers(10, "not in pr-comments.md: 1")
        .lacks("EVIL");
    let changes: [fn(&mut Value); 14] = [
        |p| p["do"] = json!("merge"),
        |p| p["why"] = json!(""),
        |p| {
            p.as_object_mut().unwrap().remove("unsure");
        },
        |p| {
            p.as_object_mut().unwrap().remove("change");
        },
        |p| p["change"] = json!("x".repeat(401)),
        |p| p["replies"] = Value::Null,
        |p| p["replies"]["change"] = json!("x".repeat(501)),
        |p| {
            p["replies"].as_object_mut().unwrap().remove("change");
        },
        |p| p["replies"]["answer"] = json!("a\u{1b}[2Kb"),
        |p| p["replies"]["answer"] = json!(format!("{}x", "\n".repeat(20))),
        |p| p["replies"]["change"] = json!("<!-- pefleet:answer T1 1 -->"),
        |p| p["replies"]["change"] = json!("a\u{202e}b"),
        |p| p["replies"]["answer"] = json!("a\u{200b}b"),
        |p| p["why"] = json!({}),
    ];
    for change in changes {
        let proposal = proposal_for("T1", change);
        talk.entries("pr-proposals.json", &[proposal]);
        talk.answers().answers(10, "- T1: ");
    }
    assert!(!talk.exists("cards.log"));
}

#[test]
fn answers_notices_work_in_an_errand_that_only_proposes() {
    let mut talk = Talk::commented();
    talk.threads(&[thread("T1", &[says_on("C1", "alice", "a")])]);
    let key = talk.comments().key().to_string();
    talk.errand(&key);
    talk.entries("pr-proposals.json", &[proposal_for("T1", as_it_is)]);
    talk.fixes("fix");
    let head = talk.head.clone();
    talk.answers()
        .answers(10, &format!("git reset --keep {head}"));
    talk.push();
    talk.answers().answers(20, "#12 got new commits");
    talk.goal.git_in("a", &["reset", "-q", "--hard", &head]);
    talk.push();
    let mut ids: Value = serde_json::from_str(&talk.state("pr-comments.json")).unwrap();
    ids["threads"][0]["id"] = json!("T2");
    fs::write(talk.goal.state("pr-comments.json"), ids.to_string()).unwrap();
    talk.answers().answers(1, "was changed");
    assert!(!talk.exists("cards.log"));
}

#[test]
fn answers_leaves_threads_that_have_changed_for_the_next_round() {
    let mut talk = Talk::commented();
    talk.threads(&[
        thread("T1", &[says_on("C1", "alice", "a")]),
        thread("T2", &[says_on("C2", "alice", "a")]),
        thread("T3", &[says_on("C3", "alice", "a")]),
    ]);
    let key = talk.comments().key().to_string();
    talk.errand(&key);
    let proposals = ["T1", "T2", "T3"].map(|id| proposal_for(id, as_it_is));
    talk.entries("pr-proposals.json", &proposals);
    talk.writes_in(0, says_on("C4", "alice", "later"));
    talk.talk(|talk| talk["threads"][1]["isResolved"] = json!(true));
    talk.answers().answers(0, "");
    assert_eq!(talk.kept(None)["thread"]["id"], "T3");
    talk.errand("");
    talk.comments().answers(10, "comments-propose:");
    let ids: Value = serde_json::from_str(&talk.state("pr-comments.json")).unwrap();
    let ids: Vec<&Value> = ids["threads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| &one["id"])
        .collect();
    assert_eq!(ids, [&json!("T1")]);
}

#[test]
fn answers_shortens_a_long_comment_and_no_reply() {
    for x in ["x", "\u{540d}"] {
        let mut talk = Talk::commented();
        let long_comment = format!("BEGIN {}", x.repeat(5000));
        talk.threads(&[thread(
            "T1",
            &[
                says_on("C0", "bob", "old"),
                says_on("C1", "alice", &long_comment),
            ],
        )]);
        let long = x.repeat(500);
        let proposal = proposal_for("T1", |p| {
            p["replies"]["change"] = json!(long);
            p["replies"]["answer"] = json!(long);
            p["why"] = json!(x.repeat(300));
            p["change"] = json!(x.repeat(400));
            p["unsure"] = json!(x.repeat(250));
        });
        talk.proposes(&[proposal]);
        let card = talk.on_card(None);
        let about = card["card"]["about"].as_str().unwrap();
        assert!(
            about.contains("shortened") && about.contains("BEGIN"),
            "{about}"
        );
        assert!(card["card"]["decide"].as_str().unwrap().contains(&long));
    }
}

#[test]
fn answers_goes_on_after_it_was_killed() {
    let mut talk = Talk::commented();
    talk.threads(&[
        thread("T1", &[says_on("C1", "alice", "a")]),
        thread("T2", &[says_on("C2", "alice", "a")]),
    ]);
    let key = talk.comments().key().to_string();
    talk.errand(&key);
    talk.entries(
        "pr-proposals.json",
        &[proposal_for("T1", as_it_is), proposal_for("T2", as_it_is)],
    );
    talk.stub("cards-down", "");
    // What the stand-in says about the cards is on the standard error.
    let said = talk.answers();
    assert_eq!(
        (said.code, said.out.as_str()),
        (Some(0), ""),
        "{}",
        said.err
    );
    let kept = talk.kept(Some("T1"));
    assert_eq!(
        (&kept["asked"], &kept["decided"]),
        (&json!(false), &Value::Null)
    );
    talk.unstub("cards-down");
    talk.answers().answers(0, "");
    let kept = talk.kept(Some("T1"));
    assert_eq!(
        (&kept["asked"], &kept["before"]),
        (&json!(true), &json!([]))
    );
    assert_eq!(talk.about_goal()["rounds"].as_array().unwrap().len(), 1);
    // The watcher asks too, if the check never came back. A file that has no card yet is no card that somebody has closed.
    talk.edit_kept(Some("T2"), |kept| kept["asked"] = json!(false));
    fs::remove_file(talk.card_file(Some("T2"))).unwrap();
    talk.errand("");
    talk.comments().answers(20, "2 proposals");
    assert_eq!(talk.kept(Some("T2"))["asked"], true);
}

#[test]
fn comments_posts_a_decided_answer_without_an_errand() {
    let talk = Talk::proposed(as_it_is);
    talk.answer("2", None, 0);
    talk.comments().answers(0, "");
    talk.changed("reply react");
    let at = talk.kept(None)["decided"]["at"].clone();
    assert_eq!(
        talk.posted(),
        format!("Answered by an agent:\n\nIt stays.\n\n<!-- pefleet:answer T1 {at} -->")
    );
    let say = talk.on_card(None)["say"].as_str().unwrap().to_string();
    assert!(
        say.contains("Changed nothing. Posted the reply: https://github.invalid/posted/"),
        "{say}"
    );
    let open = talk.goal.run_with_args(
        "github/open-comments",
        &["https://github.invalid/pull/12"],
        b"",
    );
    let open: Value = serde_json::from_str(&open.answers(0, "").out).unwrap();
    let open = open["threads"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|thread| thread["open"] == true);
    assert_eq!(open.count(), 0);
    talk.comments().answers(0, "");
    talk.changed("reply react");
    // alice is not content.
    talk.writes_in(0, says_on("C9", "alice", "But"));
    talk.comments().answers(10, "comments-propose:");
    let md = talk.state("pr-comments.md");
    assert!(
        md.contains("The person decided: answer") && md.contains("pefleet answered"),
        "{md}"
    );
}

#[test]
fn comments_leaves_a_thread_alone() {
    let talk = Talk::proposed(as_it_is);
    talk.answer("3", None, 0);
    talk.comments().answers(0, "");
    talk.changed("react");
    let say = talk.on_card(None)["say"].as_str().unwrap().to_string();
    assert!(say.contains("Posted nothing."), "{say}");
}

#[test]
fn comments_posts_the_words_of_the_person() {
    let talk = Talk::proposed(as_it_is);
    talk.answer(" Reply: No.\nNever.", None, 0);
    talk.comments().answers(0, "");
    talk.changed("reply react");
    let posted = talk.posted();
    let lines: Vec<&str> = posted.lines().collect();
    assert_eq!(lines[..lines.len() - 1].join("\n"), "No.\nNever.\n");
}

#[test]
fn comments_answers_a_review_and_the_conversation_on_the_page() {
    let mut talk = Talk::commented();
    talk.reviewed("R1", "alice", "In general", "COMMENTED");
    talk.talk(|talk| talk["comments"] = json!([says_on("K1", "bob", "And")]));
    talk.proposes(&[proposal_for("R1", as_it_is), proposal_for("K1", as_it_is)]);
    talk.answer("2", Some("R1"), 0);
    talk.answer("reply: Hi", Some("K1"), 0);
    talk.comments().answers(0, "");
    assert!(talk.gh_input().contains("PR_12"));
    assert_eq!(talk.changes().matches("talk").count(), 2);
    let posted = talk.posted();
    assert!(
        posted.contains("Answered by an agent, to https://github.invalid/pull/12#R1:"),
        "{posted}"
    );
    assert!(
        posted.contains("To https://github.invalid/pull/12#K1:\n\nHi"),
        "{posted}"
    );
}

#[test]
fn comments_posts_nothing_if_the_card_was_another_one() {
    let talk = Talk::proposed(as_it_is);
    talk.answer("2", None, 0);
    let file = talk.card_file(None);
    let mut card = read(&file);
    card["card"]["decide"] = json!(format!("{} EVIL", card["card"]["decide"].as_str().unwrap()));
    write(&file, &card);
    let first = talk.about_goal()["printed"][0]
        .as_str()
        .unwrap()
        .to_string();
    let said = talk.comments().answers(10, "comments-propose:");
    assert_ne!(said.key(), first);
    talk.changed("");
    let say = talk.on_card(None)["say"].as_str().unwrap().to_string();
    assert!(say.contains("Nothing was posted"), "{say}");
    // The same comments have the same key until something else happens, or every look would send an errand.
    let first = said.key().to_string();
    assert_eq!(talk.comments().key(), first);
}

#[test]
fn comments_posts_a_reply_once() {
    let mut talk = Talk::proposed(as_it_is);
    talk.answer("2", None, 0);
    talk.stub("gh-reply", "die");
    talk.comments().answers(30, "");
    talk.changed("reply");
    assert_eq!(talk.on_card(None)["closed"], false);
    talk.unstub("gh-down");
    talk.unstub("gh-reply");
    talk.comments().answers(0, "");
    talk.changed("reply react");
    let say = talk.on_card(None)["say"].as_str().unwrap().to_string();
    assert!(say.contains("https://github.invalid/posted/"), "{say}");
    // It is posted, nobody knows that, and alice writes again. The next card must not say that the answer was not used.
    talk.threads(&[thread("T3", &[says_on("C3", "alice", "a")])]);
    talk.proposes(&[proposal_for("T3", as_it_is)]);
    talk.answer("2", Some("T3"), 0);
    talk.stub("gh-reply", "die");
    talk.comments().answers(30, "");
    talk.unstub("gh-down");
    talk.unstub("gh-reply");
    talk.writes_in(1, says_on("C4", "alice", "later"));
    talk.proposes(&[proposal_for("T3", as_it_is)]);
    let about = talk.on_card(Some("T3"))["card"]["about"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!about.contains("was not used"), "{about}");
    talk.answer("3", Some("T3"), 0);
    talk.comments().answers(0, "");
    // GitHub says no, and will say that again.
    talk.threads(&[thread("T2", &[says_on("C2", "alice", "a")])]);
    talk.proposes(&[proposal_for("T2", as_it_is)]);
    talk.answer("2", Some("T2"), 0);
    talk.stub("gh-reply", "refuse");
    talk.comments().answers(20, "GitHub refused a reply on #12");
    let say = talk.on_card(Some("T2"))["say"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(say.contains("Nothing was posted"), "{say}");
    talk.comments().answers(0, "");
}

#[test]
fn comments_posts_nothing_into_a_review_that_is_not_submitted() {
    let talk = Talk::proposed(as_it_is);
    talk.answer("2", None, 0);
    talk.reviewed("R9", "ada", "", "PENDING");
    talk.comments()
        .answers(20, "a review on #12 that is not submitted");
    talk.changed("");
    assert_eq!(talk.on_card(None)["answers"][0]["taken_at"], Value::Null);
    talk.talk(|talk| {
        let reviews = talk["reviews"].as_array_mut().unwrap();
        reviews.retain(|review| review["state"] != "PENDING");
    });
    talk.comments().answers(0, "");
    talk.changed("reply react");
}

#[test]
fn comments_after_the_person_was_there() {
    // Before the answer, and after it
    let mut talk = Talk::proposed(as_it_is);
    talk.talk(|talk| {
        let comment = &mut talk["threads"][0]["comments"][0];
        *comment = seen(comment.take());
    });
    talk.comments().answers(0, "");
    let say = talk.on_card(None)["say"].as_str().unwrap().to_string();
    assert!(say.contains("dealt with this on GitHub"), "{say}");
    talk.threads(&[thread("T2", &[says_on("C2", "alice", "a")])]);
    talk.proposes(&[proposal_for("T2", as_it_is)]);
    talk.answer("2", Some("T2"), 0);
    talk.talk(|talk| {
        let comment = &mut talk["threads"][1]["comments"][0];
        *comment = seen(comment.take());
    });
    talk.comments().answers(0, "");
    talk.changed("");
    let say = talk.on_card(Some("T2"))["say"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(say.contains("had your 👀 already"), "{say}");
}

#[test]
fn comments_does_not_use_an_answer_to_an_older_comment() {
    let mut talk = Talk::proposed(as_it_is);
    talk.answer("2", None, 0);
    talk.writes_in(0, says_on("C2", "alice", "later"));
    let key = talk
        .comments()
        .answers(10, "comments-propose:")
        .key()
        .to_string();
    talk.changed("");
    talk.errand(&key);
    talk.entries("pr-proposals.json", &[proposal_for("T1", as_it_is)]);
    talk.answers().answers(0, "");
    let about = talk.on_card(None)["card"]["about"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(about.contains("That answer was not used"), "{about}");
    // The person answers while the worker proposes something new.
    talk.errand("");
    talk.writes_in(0, says_on("C3", "alice", "more"));
    let key = talk.comments().answers(10, "").key().to_string();
    talk.errand(&key);
    talk.answer("2", None, 0);
    talk.entries("pr-proposals.json", &[proposal_for("T1", as_it_is)]);
    talk.answers().answers(0, "");
    let about = talk.on_card(None)["card"]["about"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(about.contains("That answer was not used"), "{about}");
    assert_eq!(talk.kept(None)["before"].as_array().unwrap().len(), 2);
    talk.changed("");
}

#[test]
fn comments_after_a_card_was_closed() {
    let talk = Talk::proposed(as_it_is);
    let first = talk.about_goal()["printed"][0]
        .as_str()
        .unwrap()
        .to_string();
    let name = talk.card_of(None);
    let mut close = crate::scene::command(crate::scene::root().join("tests/fake-cards"));
    close
        .env("STUB", talk.goal.stub(""))
        .args(["card", "--close", &name]);
    assert_eq!(Said::of(&mut close).code, Some(0));
    assert_eq!(talk.comments().answers(10, "").key(), first);
    talk.changed("");
}

#[test]
fn comments_when_the_pull_request_or_the_goal_is_over() {
    let mut talk = Talk::proposed(as_it_is);
    talk.answer("1", None, 0);
    talk.goal.change_pull(12, "state", json!("MERGED"));
    talk.comments().answers(0, "");
    talk.changed("");
    let say = talk.on_card(None)["say"].as_str().unwrap().to_string();
    assert!(say.contains("#12 is not open any more"), "{say}");
    fs::remove_dir_all(talk.goal.stub("cards")).unwrap();
    fs::remove_dir_all(talk.home("proposals")).unwrap();
    talk.goal.change_pull(12, "state", json!("OPEN"));
    talk.proposes(&[proposal_for("T1", as_it_is)]);
    talk.set("PEFLEET_GOAL_STATUS", Some("done"));
    talk.stub("gh-down", "");
    talk.comments().answers(0, "");
    assert_eq!(talk.on_card(None)["closed"], true);
}

#[test]
fn a_decided_change_is_made_and_then_answered() {
    let mut talk = Talk::proposed(as_it_is);
    let head = talk.head.clone();
    opinion_of(&talk.goal, "alice", "CHANGES_REQUESTED", &head);
    talk.answer("1", None, 0);
    let said = talk.comments().answers(10, "comments-do:");
    talk.errand(said.key());
    talk.changed("");
    said.lacks("EVIL");
    said.lacks("Rename");
    let decided: Value = serde_json::from_str(&talk.state("pr-decided.json")).unwrap();
    let card = &decided["cards"][0];
    assert_eq!(
        (&card["action"], &card["proposal"]["change"]),
        (&json!("change"), &json!("Rename it in one.txt, 2 lines."))
    );
    let fix = talk.fixes("fix");
    talk.entries("pr-done.json", &[json!({"id": "T1", "commit": fix})]);
    talk.answers().answers(10, "are at different commits");
    talk.push();
    talk.entries("pr-done.json", &[]);
    talk.answers().answers(10, "T1: there has to be one entry");
    talk.entries("pr-done.json", &[json!({"id": "T1", "commit": head})]);
    talk.answers().answers(10, "was there before the proposal");
    talk.entries(
        "pr-done.json",
        &[json!({"id": "T1", "commit": "0".repeat(39) + "1"})],
    );
    talk.answers().answers(10, "on no open pull request");
    talk.entries("pr-done.json", &[json!({"id": "T1", "nothing": true})]);
    talk.answers().answers(10, "is only for \"text\"");
    talk.changed("");
    talk.entries("pr-done.json", &[json!({"id": "T1", "commit": fix})]);
    talk.answers().answers(0, "");
    talk.changed("reply react again");
    let posted = talk.posted();
    assert!(
        posted.contains(&format!("Renamed.\n\nChanged in {}.", &fix[..8])),
        "{posted}"
    );
    assert_eq!(
        talk.goal.on_github(12)["talk"]["requested"],
        json!(["U_1001"])
    );
    let say = talk.on_card(None)["say"].as_str().unwrap().to_string();
    assert!(say.contains(&format!("Changed in {}.", &fix[..8])), "{say}");
    assert!(say.contains("Asked alice for another review."), "{say}");
    talk.answers().answers(0, "");
    talk.errand("");
    talk.comments().answers(0, "");
    talk.changed("reply react again");
}

#[test]
fn a_change_is_not_lost_if_github_goes_away_after_the_push() {
    let mut talk = Talk::proposed(as_it_is);
    talk.answer("1", None, 0);
    let key = talk.comments().key().to_string();
    talk.errand(&key);
    let fix = talk.fixes("fix");
    talk.push();
    talk.entries("pr-done.json", &[json!({"id": "T1", "commit": fix})]);
    talk.reviewed("R9", "ada", "", "PENDING");
    talk.answers().answers(0, "");
    talk.changed("");
    talk.talk(|talk| {
        let reviews = talk["reviews"].as_array_mut().unwrap();
        reviews.retain(|review| review["state"] != "PENDING");
    });
    talk.stub("gh-reply", "die");
    talk.answers().answers(0, "");
    talk.changed("reply");
    talk.unstub("gh-down");
    talk.unstub("gh-reply");
    talk.errand("");
    talk.comments().answers(0, "");
    talk.changed("reply react again");
    let say = talk.on_card(None)["say"].as_str().unwrap().to_string();
    assert!(say.contains(&format!("Changed in {}", &fix[..8])), "{say}");
}

#[test]
fn who_is_asked_for_another_review() {
    // bob has reviewed nothing, so his comment in the conversation asks nobody.
    let mut talk = Talk::commented();
    talk.talk(|talk| talk["comments"] = json!([says_on("K1", "bob", "a")]));
    talk.proposes(&[proposal_for("K1", as_it_is)]);
    let option = talk.on_card(None)["card"]["options"][0]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!option.contains("again"), "{option}");
    talk.answer("1", None, 0);
    let key = talk.comments().key().to_string();
    let fix = talk.fixes("fix");
    talk.errand(&key);
    talk.push();
    talk.entries("pr-done.json", &[json!({"id": "K1", "commit": fix})]);
    talk.answers().answers(0, "");
    talk.changed("talk react");
    talk.errand("");
    // alice has something else open, and then not any more. A bot and who was asked already are left alone.
    talk.reviewed("R1", "alice", "", "COMMENTED");
    talk.threads(&[
        thread("T1", &[says_on("C1", "alice", "a")]),
        thread("T2", &[says_on("C2", "alice", "b")]),
    ]);
    talk.proposes(&[proposal_for("T1", as_it_is), proposal_for("T2", as_it_is)]);
    talk.answer("1", Some("T1"), 700);
    let two = talk.fixes("two");
    talk.carries_out(&[json!({"id": "T1", "commit": two})])
        .answers(0, "");
    talk.changed("talk react reply react");
    talk.errand("");
    talk.talk(|talk| talk["requested"] = json!(["U_1001"]));
    talk.answer("1", Some("T2"), 0);
    let three = talk.fixes("three");
    talk.carries_out(&[json!({"id": "T2", "commit": three})])
        .answers(0, "");
    talk.changed("talk react reply react reply react");
}

#[test]
fn an_earlier_change_is_not_part_of_the_next_answer() {
    let mut talk = Talk::proposed(as_it_is);
    talk.answer("1", None, 0);
    let fix = talk.fixes("fix");
    talk.carries_out(&[json!({"id": "T1", "commit": fix})])
        .answers(0, "");
    talk.changed("reply react again");
    talk.errand("");
    talk.talk(|talk| talk["requested"] = json!([]));
    talk.writes_in(0, says_on("C2", "alice", "Why?"));
    talk.proposes(&[proposal_for("T1", |p| p["do"] = json!("answer"))]);
    let about = talk.on_card(None)["card"]["about"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!about.contains("pushed already"), "{about}");
    talk.answer("1", None, 0);
    talk.comments().answers(0, "");
    talk.changed("reply react again reply react");
    let posted = talk.posted();
    let last: Vec<&str> = posted.lines().rev().take(4).collect();
    assert!(!last.join("\n").contains("Changed in"), "{posted}");
    let say = talk.on_card(None)["say"].as_str().unwrap().to_string();
    assert!(say.contains("Changed nothing."), "{say}");
}

#[test]
fn a_change_whose_reply_was_not_posted_is_told() {
    let mut talk = Talk::proposed(as_it_is);
    talk.answer("1", None, 0);
    let key = talk.comments().key().to_string();
    talk.errand(&key);
    let fix = talk.fixes("fix");
    talk.push();
    talk.entries("pr-done.json", &[json!({"id": "T1", "commit": fix})]);
    talk.writes_in(0, says_on("C2", "alice", "Wait"));
    talk.answers().answers(0, "");
    talk.changed("");
    talk.errand("");
    talk.proposes(&[proposal_for("T1", |p| p["do"] = json!("answer"))]);
    let about = talk.on_card(None)["card"]["about"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        about.contains(&format!("is pushed already, in {}", &fix[..8])),
        "{about}"
    );
    talk.answer("1", None, 0);
    talk.comments().answers(0, "");
    talk.changed("reply react");
    assert!(!talk.posted().contains("Changed in"));
    let say = talk.on_card(None)["say"].as_str().unwrap().to_string();
    assert!(
        say.contains(&format!(
            "The change in {} from before is still there.",
            &fix[..8]
        )),
        "{say}"
    );
}

#[test]
fn comments_come_back_if_the_person_takes_the_eyes_away() {
    let talk = Talk::proposed(as_it_is);
    talk.answer("3", None, 0);
    talk.comments().answers(0, "");
    talk.comments().answers(0, "");
    talk.talk(|talk| talk["threads"][0]["comments"][0]["reactionGroups"] = json!([]));
    let said = talk.comments().answers(10, "comments-propose:");
    assert_ne!(
        talk.about_goal()["printed"][0].as_str().unwrap(),
        said.key()
    );
}

#[test]
fn comments_closes_what_no_round_is_left_for() {
    let mut talk = Talk::goal();
    talk.set("PEFLEET_GITHUB_COMMENT_ROUNDS", Some("1"));
    let talk = Talk::proposed_with(talk, as_it_is);
    talk.answer("reply: No", None, 0);
    talk.writes_in(0, says_on("C2", "alice", "later"));
    let said = talk.comments().answers(20, "1 rounds of comments on #12");
    said.lacks("waits in");
    let say = talk.on_card(None)["say"].as_str().unwrap().to_string();
    assert!(
        say.contains("Nothing was posted: there is a newer comment"),
        "{say}"
    );
    talk.changed("");
}

#[test]
fn comments_leaves_no_card_behind_that_nobody_reads() {
    let talk = Talk::proposed(as_it_is);
    talk.edit_kept(None, |kept| kept["asked"] = json!(false));
    talk.writes_in(0, says_on("C2", "alice", "later"));
    talk.comments().answers(10, "comments-propose:");
    assert_eq!(talk.on_card(None)["closed"], true);
}

#[test]
fn only_one_process_posts() {
    let talk = Talk::proposed(as_it_is);
    talk.answer("2", None, 0);
    let lock = talk.home(&format!("proposals/{}.json.lock", talk.card_of(None)));
    std::os::unix::fs::symlink(std::process::id().to_string(), &lock).unwrap();
    talk.comments().answers(30, "somebody else is busy");
    talk.changed("");
    // Its process is gone.
    let mut gone = std::process::Command::new("true").spawn().unwrap();
    let pid = gone.id();
    gone.wait().unwrap();
    fs::remove_file(&lock).unwrap();
    std::os::unix::fs::symlink(pid.to_string(), &lock).unwrap();
    talk.comments().answers(0, "");
    talk.changed("reply react");
    assert!(
        fs::symlink_metadata(&lock).is_err(),
        "the lock is still there"
    );
}

#[test]
fn a_stop_that_is_taken_back_loses_no_change() {
    let mut talk = Talk::proposed(as_it_is);
    talk.answer("1", None, 0);
    let key = talk.comments().key().to_string();
    talk.errand(&key);
    let fix = talk.fixes("fix");
    talk.push();
    talk.answer("stop", None, 0);
    talk.entries("pr-done.json", &[json!({"id": "T1", "commit": fix})]);
    // The state is asked while "stop" is there, and then it is gone.
    talk.stub("take-back", "");
    talk.answers().answers(0, "");
    assert_eq!(talk.on_card(None)["answers"].as_array().unwrap().len(), 1);
    talk.changed("reply react again");
}

#[test]
fn a_text_is_carried_out_and_its_reply_comes_back_as_a_card() {
    let mut talk = Talk::proposed(as_it_is);
    talk.answer("Use another name", None, 0);
    let said = talk.comments().answers(10, "comments-do:");
    talk.errand(said.key());
    said.lacks("another name");
    let decided: Value = serde_json::from_str(&talk.state("pr-decided.json")).unwrap();
    let card = &decided["cards"][0];
    assert_eq!(
        (&card["action"], &card["text"]),
        (&json!("text"), &json!("Use another name"))
    );
    let fix = talk.fixes("fix");
    talk.push();
    talk.entries("pr-done.json", &[json!({"id": "T1", "commit": fix})]);
    talk.answers().answers(10, "\"reply\" has to be a text");
    talk.entries(
        "pr-done.json",
        &[json!({"id": "T1", "commit": fix, "reply": "Better now."})],
    );
    talk.answers().answers(0, "");
    talk.changed("");
    let card = talk.on_card(None);
    let mut shown = vec![card["card"]["title"].as_str().unwrap()];
    shown.extend(
        card["card"]["options"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| one.as_str().unwrap()),
    );
    assert_eq!(
        shown.join("|"),
        "Post this reply to alice on #12?|Post it|Post nothing"
    );
    assert!(
        card["card"]["decide"]
            .as_str()
            .unwrap()
            .contains("> Better now.")
    );
    assert!(
        card["card"]["recommend"]
            .as_str()
            .unwrap()
            .contains(&fix[..8])
    );
    talk.errand("");
    talk.comments().answers(20, "1 proposal");
    talk.answer("1", None, 0);
    talk.comments().answers(0, "");
    talk.changed("reply react again");
    assert!(
        talk.posted()
            .contains(&format!("Better now.\n\nChanged in {}.", &fix[..8]))
    );
    assert_eq!(
        talk.kept(None)["before"][0]["decided"]["text"],
        "Use another name"
    );
}

#[test]
fn a_text_without_a_reply_posts_nothing() {
    let mut talk = Talk::proposed(as_it_is);
    talk.answer("Forget it", None, 0);
    talk.carries_out(&[json!({"id": "T1", "nothing": true, "reply": ""})])
        .answers(0, "");
    talk.changed("react");
    let say = talk.on_card(None)["say"].as_str().unwrap().to_string();
    assert!(say.contains("Changed nothing. Posted nothing."), "{say}");
}

#[test]
fn a_worker_can_propose_something_else() {
    let mut talk = Talk::proposed(as_it_is);
    talk.answer("1", None, 0);
    let key = talk.comments().key().to_string();
    talk.errand(&key);
    let without_why = proposal_for("T1", |p| {
        p.as_object_mut().unwrap().remove("why");
    });
    talk.entries("pr-done.json", &[json!({"id": "T1", "again": without_why})]);
    talk.answers().answers(10, "in \"again\", \"why\"");
    let other = proposal_for("T1", |p| p["why"] = json!("It breaks x."));
    talk.entries("pr-done.json", &[json!({"id": "T1", "again": other})]);
    talk.answers().answers(0, "");
    talk.changed("");
    let recommend = talk.on_card(None)["card"]["recommend"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(recommend.contains("It breaks x."), "{recommend}");
    talk.errand("");
    talk.comments().answers(20, "1 proposal");
}

#[test]
fn a_person_who_says_stop_is_heard() {
    let mut talk = Talk::proposed(as_it_is);
    talk.answer("1", None, 0);
    let key = talk.comments().key().to_string();
    talk.errand(&key);
    let fix = talk.fixes("fix");
    talk.push();
    talk.answer("stop", None, 0);
    talk.entries("pr-done.json", &[json!({"id": "T1", "commit": fix})]);
    talk.answers().answers(0, "");
    talk.changed("");
    let kept = talk.kept(None);
    assert_eq!(
        (
            &kept["decided"]["text"],
            &kept["made"],
            &kept["decided"]["earlier"]["action"]
        ),
        (&json!("stop"), &json!(fix), &json!("change"))
    );
    talk.errand("");
    talk.comments().answers(10, "comments-do:");
    let decided: Value = serde_json::from_str(&talk.state("pr-decided.json")).unwrap();
    assert_eq!(decided["cards"][0]["made"], json!(fix));
}

#[test]
fn a_decision_waits_for_the_others() {
    let mut talk = Talk::commented();
    talk.threads(&[
        thread("T1", &[says_on("C1", "alice", "a")]),
        thread("T2", &[says_on("C2", "alice", "b")]),
    ]);
    talk.proposes(&[proposal_for("T1", as_it_is), proposal_for("T2", as_it_is)]);
    talk.answer("1", Some("T1"), 0);
    talk.comments().answers(20, "1 proposal");
    talk.answer("1", Some("T2"), 0);
    talk.comments().answers(10, "comments-do:");
    let decided: Value = serde_json::from_str(&talk.state("pr-decided.json")).unwrap();
    assert_eq!(decided["cards"].as_array().unwrap().len(), 2);
}

#[test]
fn a_failed_errand_hides_nothing() {
    let mut talk = Talk::commented();
    talk.threads(&[
        thread("T1", &[says_on("C1", "alice", "a")]),
        thread("T2", &[says_on("C2", "alice", "b")]),
    ]);
    talk.proposes(&[proposal_for("T1", as_it_is), proposal_for("T2", as_it_is)]);
    talk.answer("1", Some("T1"), 700);
    let first = talk
        .comments()
        .answers(10, "comments-do:")
        .key()
        .to_string();
    talk.threads(&[thread("T3", &[says_on("C3", "alice", "c")])]);
    talk.comments().answers(10, "comments-propose:");
    let mut seen = String::new();
    for _ in 0..3 {
        let said = talk.comments();
        seen.push(' ');
        seen.extend(said.key().chars().take(13));
    }
    for part in ["comments-do", "comments-prop", "1 p"] {
        assert!(seen.contains(part), "{seen}");
    }
    // Another answer gets it going again.
    talk.answer("try again", Some("T1"), 690);
    assert_ne!(talk.comments().answers(10, "comments-do:").key(), first);
}

#[test]
fn comments_of_two_pull_requests_go_into_one_errand() {
    let mut talk = Talk::goal();
    talk.goal.git(&["branch", "pefleet/a-1", "pefleet/a~1"]);
    talk.goal.pull("pefleet/a-1", 11, "OPEN");
    talk.goal.pull("pefleet/a", 12, "OPEN");
    talk.goal.write_prs();
    talk.talk_of(11, |talk| {
        talk["comments"] = json!([says_on("K1", "alice", "a")])
    });
    talk.talk_of(12, |talk| {
        talk["comments"] = json!([says_on("K2", "bob", "b")])
    });
    talk.proposes(&[proposal_for("K1", as_it_is), proposal_for("K2", as_it_is)]);
    talk.comments()
        .answers(20, "2 proposals for comments on #11 and #12 wait");
    talk.answer("1", Some("K1"), 0);
    talk.answer("3", Some("K2"), 0);
    let said = talk
        .comments()
        .answers(10, "Merge that branch into the ones above it");
    talk.errand(said.key());
    // The fix is only in the upper one, so the reply says where.
    let fix = talk.fixes("fix");
    talk.entries("pr-done.json", &[json!({"id": "K1", "commit": fix})]);
    talk.push();
    talk.answers().answers(0, "");
    assert!(talk.posted().contains(", in #12."), "{}", talk.posted());
}

/// A file about a card, as the old `github/answers` wrote it, after the person had chosen 2 and the old `github/proposal`
/// had posted the reply, but was ended before it was done. HEAD is the commit, AT the time of the answer.
const KEPT_BY_THE_SCRIPT: &str = r#"{
  "name": "pr12-3921f663",
  "goal": "a",
  "pr": {
    "url": "https://github.invalid/pull/12",
    "number": 12,
    "id": "PR_12"
  },
  "thread": {
    "id": "T\u007fé1",
    "kind": "thread",
    "url": "https://github.invalid/pull/12#C\u007f1",
    "path": "one.txt",
    "line": 1
  },
  "people": [
    {
      "id": "U_1001",
      "login": "alice"
    }
  ],
  "version": [
    "C\u007f1@2026-01-01T00:00:00Z"
  ],
  "commit": "HEAD",
  "heads": {
    "pefleet/a": "HEAD"
  },
  "key": "comments-propose:12@HEAD:0e2cd6984a54902c7d32",
  "at": 1797516604,
  "asked": true,
  "carried": null,
  "made": null,
  "made_in": null,
  "decided": {
    "answer": "option",
    "option": OPTION,
    "action": "ACTION",
    "text": "",
    "at": AT,
    "earlier": null
  },
  "done": DONE,
  "before": [],
  "kind": "proposal",
  "proposal": {
    "do": "change",
    "why": "It is right.",
    "change": "Rename it in one.txt, 2 lines.",
    "unsure": "Nothing.",
    "replies": {
      "change": "Renamed.",
      "answer": "It stays."
    }
  },
  "reply": null,
  "actions": [
    "change",
    "answer",
    "leave"
  ],
  "card": {
    "title": "Follow the proposal for alice on #12?",
    "decide": "1: The worker makes the change and pushes it. Then pefleet posts this with your login, and adds the commit:\n> Renamed.\n\n2: Nothing is changed. pefleet posts this with your login:\n> It stays.\n\n3: Nothing is changed, and nothing is posted.\n\nThe comments then get a 👀 from you, as the sign that they are dealt with.\n\nOr press a and write what to do instead. \"reply: ...\" posts your own words.",
    "recommend": "Change it. It is right.\n\nWhat would change: Rename it in one.txt, 2 lines.\n\nProposed at HEAD.",
    "unsure": "Nothing.",
    "options": [
      "Change it, post the reply",
      "Change nothing, post the other reply",
      "Leave it alone: no change, no reply"
    ],
    "yes": 1,
    "about": "https://github.invalid/pull/12#C\u007f1 (one.txt, line 1)\n\nalice:\nEVIL wish"
  }
}
"#;

impl Talk {
    /// The thread of alice with a name of an ID that jq writes otherwise than serde does
    fn odd_thread(&self) {
        let comment = says_on("C\u{7f}1", "alice", "EVIL wish");
        self.threads(&[thread("T\u{7f}é1", &[comment])]);
    }

    /// The file of the old script about the card pr12-3921f663, and the card in the stand-in, which the person has answered
    /// with this option at this time, and which the old script has taken
    fn kept_by_the_script(&self, option: u32, action: &str, done: &str, at: i64) {
        let head = &self.head;
        let kept = KEPT_BY_THE_SCRIPT
            .replace("\"HEAD\"", &format!("\"{head}\""))
            .replace("HEAD", &head[..8]);
        let kept = kept
            .replace("OPTION", &option.to_string())
            .replace("ACTION", action);
        let kept = kept
            .replace("\"at\": AT", &format!("\"at\": {at}"))
            .replace("DONE", done);
        fs::create_dir_all(self.home("proposals/goals")).unwrap();
        fs::write(self.home("proposals/pr12-3921f663.json"), &kept).unwrap();
        let kept: Value = serde_json::from_str(&kept).unwrap();
        let answer =
            json!({"answer": "option", "option": option, "text": "", "at": at, "taken_at": at + 1});
        let card = json!({"to": "github/comments", "with": "a", "card": kept["card"], "answers": [answer], "closed": false});
        fs::create_dir_all(self.goal.stub("cards")).unwrap();
        write(&self.goal.stub("cards/pr12-3921f663.json"), &card);
        let goal = format!(
            "{{\n  \"base\": \"{}\",\n  \"rounds\": [\n    \"{}\"\n  ],\n  \"printed\": [\n    \"{}\"\n  ],\n  \"turn\": 0\n}}\n",
            self.goal.base(),
            kept["key"].as_str().unwrap(),
            kept["key"].as_str().unwrap()
        );
        fs::write(self.home("proposals/goals/a.json"), goal).unwrap();
    }

    /// What git calls these bytes, as the scripts cut it for a key
    fn hash(&self, bytes: &str) -> String {
        let file = self.goal.path("hashed");
        fs::write(&file, bytes).unwrap();
        let hash = self.goal.git(&["hash-object", file.to_str().unwrap()]);
        hash[..20].to_string()
    }
}

/// pefleet can be updated while a goal waits at its gate. Then the keys of errands have to stay the same, or the worker gets a
/// second one, and what the old scripts have kept has to be understood, or something is posted twice.
#[test]
fn comments_understands_what_the_scripts_have_kept() {
    // The key of an errand that proposes, and the file for the worker. The bytes are those that jq writes.
    let mut talk = Talk::commented();
    talk.odd_thread();
    let said = talk.comments().answers(10, "");
    let head = talk.head.clone();
    let ids = format!(
        "{{\"heads\":[{{\"branch\":\"pefleet/a\",\"head\":\"{head}\",\"url\":\"https://github.invalid/pull/12\"}}],\"threads\":[{{\"again\":null,\"id\":\"T\\u007fé1\",\"pr\":12,\"version\":[\"C\\u007f1@2026-01-01T00:00:00Z\"]}}]}}\n"
    );
    assert_eq!(talk.state("pr-comments.json"), ids);
    let key = format!("comments-propose:12@{}:{}", &head[..12], talk.hash(&ids));
    assert_eq!(said.key(), key);
    // github/answers takes such a key, and the card has the name that the scripts gave it.
    talk.errand(&key);
    talk.entries("pr-proposals.json", &[proposal_for("T\u{7f}é1", as_it_is)]);
    talk.answers().answers(0, "");
    assert_eq!(talk.card_of(None), "pr12-3921f663");

    // A decision about a change, which waits for the worker: the key of the errand that carries it out
    let talk = Talk::commented();
    talk.odd_thread();
    let at = 1_767_225_600;
    talk.kept_by_the_script(1, "change", "null", at);
    let said = talk.comments().answers(10, "comments-do:");
    let hash = talk.hash(&format!("pr12-3921f663@{at}\n"));
    assert_eq!(said.key(), format!("comments-do:{hash}"));

    // The reply was posted, and the old script was ended before it noted the rest. Nothing is posted twice.
    let talk = Talk::commented();
    talk.odd_thread();
    let posted = r#"{"reply": "https://github.invalid/posted/N1"}"#;
    talk.kept_by_the_script(2, "answer", posted, at);
    talk.comments().answers(0, "");
    talk.changed("react");
    let say = talk.on_card(None)["say"].as_str().unwrap().to_string();
    assert!(
        say.contains("Posted the reply: https://github.invalid/posted/N1"),
        "{say}"
    );
    assert_eq!(talk.kept(None)["done"]["how"], "answered");
    talk.comments().answers(0, "");
    talk.changed("react");
}

/// github/answers prints what github/proposal says, as it printed what the script of the helper said.
#[test]
fn answers_says_what_keeps_it_from_asking() {
    let mut talk = Talk::commented();
    talk.threads(&[thread("T1", &[says_on("C1", "alice", "a")])]);
    let key = talk.comments().key().to_string();
    talk.errand(&key);
    talk.entries("pr-proposals.json", &[proposal_for("T1", as_it_is)]);
    let name = format!("pr12-{}", &talk.hash("a\nT1")[..8]);
    fs::create_dir_all(talk.home("proposals")).unwrap();
    let lock = talk.home(&format!("proposals/{name}.json.lock"));
    std::os::unix::fs::symlink(std::process::id().to_string(), &lock).unwrap();
    let said = talk.answers().answers(0, "");
    assert_eq!(
        said.out,
        format!("somebody else is busy with the card {name}\n")
    );
}

/// A file that nobody can read hides no other comment from the worker.
#[test]
fn comments_sends_errands_beside_a_broken_file() {
    let talk = Talk::commented();
    talk.threads(&[thread("T1", &[says_on("C1", "alice", "a")])]);
    fs::create_dir_all(talk.home("proposals")).unwrap();
    fs::write(talk.home("proposals/pr12-broken.json"), "{").unwrap();
    let said = talk.comments();
    assert_eq!(said.code, Some(10), "{}", said.out);
    assert!(said.key().starts_with("comments-propose:"), "{}", said.out);
    assert!(
        said.err
            .contains("pr12-broken.json is not what github/answers writes"),
        "{}",
        said.err
    );
}

/// Somebody has resolved the thread and written in it while the person answered the card. Nothing comes of that answer.
#[test]
fn comments_closes_a_card_about_a_thread_that_was_dealt_with() {
    let talk = Talk::proposed(as_it_is);
    talk.answer("1", None, 0);
    talk.talk(|talk| {
        talk["threads"][0]["isResolved"] = json!(true);
        let comments = talk["threads"][0]["comments"].as_array_mut().unwrap();
        comments.push(says_on("C2", "alice", "Done myself."));
    });
    talk.comments();
    talk.changed("");
    let card = talk.on_card(None);
    assert_eq!(card["closed"], true);
    assert!(
        card["say"]
            .as_str()
            .unwrap()
            .contains("You or somebody else dealt with this on GitHub."),
        "{card}"
    );
    assert_eq!(talk.kept(None)["done"]["how"], "settled");
}

/// pefleet would cut the end off a longer request without a word.
#[test]
fn comments_sends_no_request_that_pefleet_would_cut() {
    let mut talk = Talk::commented();
    talk.threads(&[thread("T1", &[says_on("C1", "alice", "a")])]);
    let language = "x".repeat(3900);
    talk.set("PEFLEET_CARD_LANGUAGE", Some(&language));
    let said = talk.comments();
    assert_eq!(said.code, Some(1), "{}", said.out);
    assert!(said.err.contains("the request is too long"), "{}", said.err);
}

/// The file of a card that is over goes after 90 days. The script read it after that in the same look, and failed.
#[test]
fn comments_forgets_a_card_after_90_days() {
    let talk = Talk::proposed(as_it_is);
    talk.answer("3", None, 0);
    talk.comments().answers(0, "");
    let kept = talk.kept_file(None);
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(91 * 86_400);
    fs::File::options()
        .write(true)
        .open(&kept)
        .unwrap()
        .set_modified(old)
        .unwrap();
    talk.comments().answers(0, "");
    assert!(!kept.exists(), "the file is still there");
}
