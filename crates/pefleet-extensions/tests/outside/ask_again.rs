//! `github/ask-again`: asks reviewers again whose last review is for an older commit, after the person has said yes to a
//! card. The cards are `tests/fake-cards`, and `crates/pefleet/tests/outside/ask_again.rs` keeps that one honest.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::open_comments::{PEOPLE, copies, says_on, seen, talk, thread, threads};
use crate::scene::{Goal, Said, check_run, command, root};

const ASK_AGAIN: &str = "github/ask-again";

/// A review in the form of the API, on a day in January
fn said_by(login: &str, state: &str, commit: &str, day: u32) -> Value {
    json!({
        "state": state, "submittedAt": format!("2026-01-0{day}T00:00:00Z"), "authorCanPushToRepository": true,
        "author": {"__typename": "User", "login": login, "id": format!("U_{login}")}, "commit": {"oid": commit},
    })
}

/// The goal a, with what the watcher needs around it
struct Asking {
    goal: Goal,
    /// The commit that the reviews are about
    old: String,
}

impl Asking {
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
        let old = goal.tip("pefleet/a");
        Asking { goal, old }
    }

    /// The goal a with pull request 12, whose commit has a review of alice, in this state
    fn left_behind(state: &str) -> Self {
        let asking = Asking::goal();
        asking.goal.pull("pefleet/a", 12, "OPEN");
        asking.goal.write_prs();
        asking.reviewed_by(12, &[said_by("alice", state, &asking.old, 1)]);
        let users = ["alice", "bob", "carol", "dave"]
            .map(|login| json!({"id": format!("U_{login}"), "login": login}));
        fs::write(asking.goal.stub("gh-users.json"), json!(users).to_string()).unwrap();
        asking
    }

    /// The same, after a push and with a card
    fn left_behind_and_asked(state: &str) -> Self {
        let mut asking = Asking::left_behind(state);
        asking.push_to_12("Fix the list");
        asking
            .twice()
            .answers(20, "another review of #12 waits in pefleet inbox");
        asking
    }

    /// The watcher `github/comments` is at the gate of the goal too, alice wants changes and is left behind at pull request
    /// 12, and it has these threads.
    fn left_behind_with_comments(threads_now: &[Value]) -> Self {
        let mut asking = Asking::left_behind("CHANGES_REQUESTED");
        asking.push_to_12("more");
        let none = json!({"threads": [], "reviews": [], "comments": []});
        asking.goal.change_pull(12, "talk", none);
        asking.goal.run("github/comments").answers(0, "");
        if !threads_now.is_empty() {
            threads(&asking.goal, threads_now);
        }
        asking
    }

    /// Set a variable for the extensions, or take it away with `None`
    fn set(&mut self, name: &'static str, value: Option<&str>) {
        self.goal.set.retain(|(known, _)| *known != name);
        if let Some(value) = value {
            self.goal.set.push((name, value.into()));
        }
    }

    /// The reviews of a pull request, and nothing else that differs from one of ada that nobody has reviewed
    fn reviewed_by(&self, number: u32, reviews: &[Value]) {
        let behind = json!({"reviews": {"nodes": reviews}});
        self.goal.change_pull(number, "behind", behind);
    }

    /// Change what the query `behind` says about pull request 12.
    fn behind(&self, edit: impl FnOnce(&mut Value)) {
        self.goal.edit_pull(12, |pull| edit(&mut pull["behind"]));
    }

    /// Commit something to the worktree of the goal, and push it to pull request 12.
    fn push_to_12(&mut self, subject: &str) {
        let file = self.goal.worktree().join("pushed.txt");
        let before = fs::read_to_string(&file).unwrap_or_default();
        fs::write(&file, format!("{before}{subject}\n")).unwrap();
        self.goal.git_in("a", &["add", "."]);
        self.goal.git_in("a", &["commit", "-q", "-m", subject]);
        self.push();
    }

    /// GitHub has what the branch of the goal has now.
    fn push(&self) {
        let head = self.goal.tip("pefleet/a");
        self.goal.change_pull(12, "headRefOid", json!(head));
    }

    /// The base goes on, with the file `name`.
    fn on_main(&self, name: &str) {
        fs::write(self.goal.repo().join(name), format!("{name} on main\n")).unwrap();
        self.goal.git(&["add", name]);
        self.goal.git(&["commit", "-q", "-m", name]);
    }

    fn checks(&self, checks: &[Value]) {
        self.goal.checks(12, checks);
    }

    /// One look. Nothing that GitHub has from strangers comes through.
    #[track_caller]
    fn again(&self) -> Said {
        let said = self.goal.run(ASK_AGAIN);
        let all = format!("{}{}", said.out, said.err);
        assert!(!all.contains("EVIL"), "{all}");
        said
    }

    /// Two looks, because the first one at a new commit asks nothing
    #[track_caller]
    fn twice(&self) -> Said {
        self.again().answers(0, "");
        self.again()
    }

    /// The only card of a pull request
    #[track_caller]
    fn the_card(&self, number: u32) -> PathBuf {
        let prefix = format!("ask{number}-");
        let mut found = cards(&self.goal.stub("cards"));
        found.retain(|card| file_name(card).starts_with(&prefix));
        assert_eq!(found.len(), 1, "{found:?}");
        found.pop().unwrap()
    }

    fn card(&self, number: u32) -> Value {
        read(&self.the_card(number))
    }

    /// A text of the card of pull request 12, such as its title
    fn shown(&self, key: &str) -> String {
        let card = self.card(12);
        card["card"][key].as_str().unwrap().to_string()
    }

    /// The person answers the card of pull request 12 with yes, no or text.
    fn card_says(&self, answer: &str, text: &str) {
        let path = self.the_card(12);
        let mut card = read(&path);
        let answer =
            json!({"answer": answer, "option": null, "text": text, "at": 1, "taken_at": null});
        match card.get_mut("answers") {
            Some(Value::Array(answers)) => answers.push(answer),
            _ => card["answers"] = json!([answer]),
        }
        fs::write(&path, card.to_string()).unwrap();
    }

    /// The card is closed, with this report
    #[track_caller]
    fn closed(&self, report: &str, number: u32) {
        let card = self.card(number);
        assert_eq!(
            (&card["closed"], &card["say"]),
            (&json!(true), &json!(report))
        );
    }

    /// Whom GitHub was asked for a review, in this order
    #[track_caller]
    fn requests(&self, logins: &str) {
        let calls = fs::read_to_string(self.goal.stub("gh-calls.log")).unwrap_or_default();
        let asked = calls
            .lines()
            .filter(|call| call.contains("query=mutation again("));
        let asked = asked.map(|call| call.rsplit_once(" user=U_").unwrap().1.trim());
        assert_eq!(asked.collect::<Vec<_>>().join(" "), logins, "who was asked");
    }

    /// How many cards were written
    #[track_caller]
    fn cards_written(&self, count: usize) {
        let log = fs::read_to_string(self.goal.stub("cards.log")).unwrap_or_default();
        let written = log.lines().filter(|line| {
            line.starts_with("ask") && line.contains(" --to ") && line.ends_with(" - ")
        });
        assert_eq!(written.count(), count, "cards written");
    }

    /// Was any card written?
    fn wrote_a_card(&self) -> bool {
        let log = fs::read_to_string(self.goal.stub("cards.log")).unwrap_or_default();
        log.contains("--from")
    }

    /// What the watcher keeps
    fn kept(&self) -> PathBuf {
        self.goal.state("ask-again.json")
    }

    fn stub(&self, name: &str, text: &str) {
        fs::write(self.goal.stub(name), format!("{text}\n")).unwrap();
    }

    fn unstub(&self, name: &str) {
        fs::remove_file(self.goal.stub(name)).unwrap();
    }
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap().to_string_lossy().into()
}

/// The cards that the stand-in has
fn cards(dir: &Path) -> Vec<PathBuf> {
    let files = fs::read_dir(dir).into_iter().flatten();
    let mut files: Vec<PathBuf> = files.map(|file| file.unwrap().path()).collect();
    files.retain(|file| file.extension().is_some_and(|end| end == "json"));
    files.sort();
    files
}

/// Copy a directory over another one, as `cp -R from/. to/` does.
fn copy_over(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_over(&path, &target);
        } else {
            fs::copy(&path, &target).unwrap();
        }
    }
}

#[test]
fn github_ask_again_without_pull_requests() {
    let asking = Asking::goal();
    asking.again().answers(0, "");
    fs::write(asking.goal.state("prs.json"), "[]\n").unwrap();
    asking.again().answers(0, "");
    assert_eq!(asking.goal.gh_calls(""), 0);
    for bad in ["", "{}", r#"[{"url": 1}]"#, "no json", "[] []"] {
        fs::write(asking.goal.state("prs.json"), format!("{bad}\n")).unwrap();
        asking.again().answers(1, "is not what");
    }
}

/// Nobody is asked about a pull request that a worker has written into `prs.json` beside the one that a person has named.
#[test]
fn github_ask_again_asks_only_about_the_named_pull_request() {
    let mut asking = Asking::left_behind("CHANGES_REQUESTED");
    asking.set(
        "PEFLEET_GOAL_PULL_REQUEST",
        Some("https://github.invalid/pull/99"),
    );
    asking.push_to_12("Fix the list");
    asking.twice().answers(0, "");
    assert!(cards(&asking.goal.stub("cards")).is_empty());
    asking.set(
        "PEFLEET_GOAL_PULL_REQUEST",
        Some("https://github.invalid/pull/12"),
    );
    asking
        .twice()
        .answers(20, "another review of #12 waits in pefleet inbox");
}

#[test]
fn github_ask_again_leaves_closed_and_merged_pull_requests_alone() {
    let mut asking = Asking::left_behind("APPROVED");
    asking.again().answers(0, "");
    asking.push_to_12("Fix the list");
    // GitHub says that it is closed, while prs.json still says that it is open.
    asking.goal.change_pull(12, "state", json!("CLOSED"));
    asking.twice().answers(0, "");
    // One that prs.json calls merged is not even looked at.
    asking.goal.change_pull(12, "state", json!("MERGED"));
    asking.goal.write_prs();
    let before = asking.goal.gh_calls("");
    asking.twice().answers(0, "");
    assert_eq!(asking.goal.gh_calls(""), before);
    asking.cards_written(0);
    asking.requests("");
}

#[test]
fn github_ask_again_after_a_yes() {
    let mut asking = Asking::left_behind("APPROVED");
    let said = asking.again().answers(0, "");
    assert_eq!(said.out, "");
    asking.again().answers(0, "");
    asking.push_to_12("Fix the list");
    let said = asking.twice().answers(20, "");
    assert_eq!(
        said.out,
        "The question whether to ask for another review of #12 waits in pefleet inbox\n"
    );
    asking.requests("");
    assert_eq!(asking.shown("title"), "Ask alice again to review #12?");
    let about = asking.shown("about");
    let old = &asking.old[..7];
    assert!(
        about.contains(&format!(
            "alice approved {old} on 2026-01-01, 1 commit ago."
        )),
        "{about}"
    );
    let listed = about.lines().any(|line| {
        let Some((id, subject)) = line
            .strip_prefix("- ")
            .and_then(|rest| rest.split_once(' '))
        else {
            return false;
        };
        id.len() >= 7
            && id.bytes().all(|byte| byte.is_ascii_hexdigit())
            && subject == "Fix the list"
    });
    assert!(listed, "{about}");
    let decide = asking.shown("decide");
    assert!(
        decide.contains("github/mergeable says no to a merge until alice has answered"),
        "{decide}"
    );
    let card = asking.card(12);
    assert_eq!(
        (&card["to"], &card["with"]),
        (&json!("github/ask-again"), &json!("a"))
    );
    asking.again().answers(20, "");
    asking.cards_written(1);
    asking.requests("");
    asking.card_says("yes", "");
    asking.again().answers(0, "");
    asking.requests("alice");
    asking.closed("Asked alice for another review of #12.", 12);
    asking.again().answers(0, "");
    asking.requests("alice");
    asking.cards_written(1);
    // They have taken the request back.
    asking.behind(|behind| {
        behind.as_object_mut().unwrap().remove("reviewRequests");
    });
    asking.again().answers(0, "");
    asking.requests("alice");
    asking.cards_written(1);
}

#[test]
fn github_ask_again_not_before_another_commit_after_a_no() {
    let mut asking = Asking::left_behind_and_asked("CHANGES_REQUESTED");
    let old = asking.old[..7].to_string();
    assert!(
        asking
            .shown("about")
            .contains(&format!("alice wanted changes at {old}"))
    );
    assert!(asking.shown("recommend").contains("what alice wanted"));
    assert!(!asking.shown("decide").contains("mergeable"));
    asking.card_says("no", "");
    asking.again().answers(0, "");
    asking.closed(
        "Asked nobody. The next question comes with another commit on #12.",
        12,
    );
    asking.twice().answers(0, "");
    asking.requests("");
    asking.cards_written(1);
    asking.push_to_12("Another one");
    asking.twice().answers(20, "");
    asking.cards_written(2);
    assert!(asking.shown("about").contains("2 commits ago"));
    assert!(!asking.shown("about").contains("Your last answer"));
}

#[test]
fn github_ask_again_only_people_who_are_left_behind() {
    let mut asking = Asking::left_behind("APPROVED");
    asking.push_to_12("more");
    let head = asking.goal.tip("pefleet/a");
    let old = asking.old.clone();
    let filters: [(&str, Value); 6] = [
        ("/author/login", json!("ada")),
        ("/author/__typename", json!("Bot")),
        ("/authorCanPushToRepository", json!(false)),
        ("/commit/oid", json!(head)),
        ("/author", Value::Null),
        ("/author/login", json!("a sentence")),
    ];
    for (place, value) in filters {
        asking.reviewed_by(12, &[said_by("alice", "CHANGES_REQUESTED", &old, 1)]);
        asking.behind(|behind| {
            *behind["reviews"]["nodes"][0].pointer_mut(place).unwrap() = value;
        });
        let said = asking.twice().answers(0, "");
        assert_eq!(said.out, "", "{place}");
    }
    asking.reviewed_by(12, &[said_by("alice", "APPROVED", &old, 1)]);
    asking.behind(|behind| behind["author"] = json!({"login": "alice"}));
    asking.twice().answers(0, "");
    asking.behind(|behind| {
        behind["author"] = json!({"login": "ada"});
        behind["reviewRequests"] = json!({"nodes": [{"requestedReviewer": null}, {"requestedReviewer": {}}, {"requestedReviewer": {"login": "alice"}}]});
    });
    asking.twice().answers(0, "");
    let both = [
        said_by("alice", "APPROVED", &head, 2),
        said_by("alice", "CHANGES_REQUESTED", &old, 1),
    ];
    asking.reviewed_by(12, &both);
    asking.twice().answers(0, "");
    assert!(!asking.wrote_a_card());
    let both = [
        said_by("alice", "CHANGES_REQUESTED", &old, 1),
        said_by("alice", "APPROVED", &head, 2),
    ];
    asking.reviewed_by(12, &both);
    asking.twice().answers(0, "");
    asking.reviewed_by(12, &[said_by("alice", "APPROVED", &old, 1)]);
    asking.goal.change_pull(12, "viewer", json!("alice"));
    asking.twice().answers(0, "");
    asking.goal.edit_pull(12, |pull| {
        pull.as_object_mut().unwrap().remove("viewer");
    });
    // The last one counts, and one that was dismissed is one too. The name of a team may be missing.
    let both = [
        said_by("alice", "DISMISSED", &old, 2),
        said_by("alice", "APPROVED", &old, 1),
    ];
    asking.reviewed_by(12, &both);
    let unread = json!([["reviewRequests", "nodes", 0, "requestedReviewer"]]);
    asking.goal.change_pull(12, "unread", unread);
    asking.again().answers(20, "");
    assert!(asking.shown("about").contains("that was dismissed"));
    assert!(asking.shown("recommend").contains("Yes."));
    asking.goal.change_pull(12, "unread", json!([["reviews"]]));
    asking.again().answers(30, "there are errors");
}

#[test]
fn github_ask_again_not_if_only_the_base_was_brought_in() {
    let asking = Asking::left_behind("APPROVED");
    asking.on_main("base");
    asking
        .goal
        .git_in("a", &["merge", "-q", "-m", "base", "main"]);
    asking.push();
    asking
        .goal
        .change_pull(12, "baseTip", json!(asking.goal.tip("main")));
    asking.twice().answers(0, "");
    // The commit at the base is not here, but the branch of the remote is
    asking
        .goal
        .change_pull(12, "baseTip", json!("c".repeat(40)));
    asking.again().answers(20, "");
    asking.card_says("no", "");
    asking.again();
    asking
        .goal
        .git(&["update-ref", "refs/remotes/origin/main", "main"]);
    fs::remove_file(asking.kept()).unwrap();
    asking.twice().answers(0, "");
    // Whoever wanted changes is still waiting for something.
    asking.reviewed_by(12, &[said_by("alice", "CHANGES_REQUESTED", &asking.old, 1)]);
    asking.again().answers(20, "");
    assert!(
        asking
            .shown("about")
            .contains("only the base was brought in")
    );
}

#[test]
fn github_ask_again_waits_for_the_checks() {
    let mut asking = Asking::left_behind("APPROVED");
    asking.push_to_12("more");
    asking
        .goal
        .change_pull(12, "mergeable", json!("CONFLICTING"));
    asking.twice().answers(0, "");
    asking.goal.change_pull(12, "mergeable", json!("UNKNOWN"));
    asking.checks(&[check_run("a", Some("FAILURE"))]);
    asking.again().answers(0, "");
    asking.checks(&[check_run("a", None)]);
    asking.again().answers(0, "");
    assert!(!asking.wrote_a_card());
    asking.set("PEFLEET_GITHUB_CI_IGNORE", Some("^a$"));
    asking.again().answers(20, "");
    let unsure = asking.shown("unsure");
    assert!(
        unsure.contains("Apart from those that PEFLEET_GITHUB_CI_IGNORE leaves out"),
        "{unsure}"
    );
    asking.set("PEFLEET_GITHUB_CI_IGNORE", Some("("));
    asking.again().answers(20, "");
    asking.card_says("no", "");
    asking.again();
    asking.push_to_12("other");
    asking.again();
    asking.again().answers(1, "github/ci is broken");
}

#[test]
fn github_ask_again_about_several_people() {
    let asking_people = |asking: &Asking, people: &[(&str, &str)]| {
        let reviews: Vec<Value> = people
            .iter()
            .map(|(login, state)| said_by(login, state, &asking.old, 1))
            .collect();
        asking.reviewed_by(12, &reviews);
    };
    let mut asking = Asking::left_behind("APPROVED");
    let long = "l".repeat(38);
    asking_people(
        &asking,
        &[("alice", "APPROVED"), ("bob", "CHANGES_REQUESTED")],
    );
    asking.push_to_12("more");
    asking.twice().answers(20, "");
    assert_eq!(
        asking.shown("title"),
        "Ask alice and bob again to review #12?"
    );
    // One more at the same commit, and one less, with the same card
    let three = [
        ("alice", "APPROVED"),
        ("bob", "CHANGES_REQUESTED"),
        ("carol", "APPROVED"),
    ];
    asking_people(&asking, &three);
    asking.again().answers(20, "");
    assert_eq!(
        asking.shown("title"),
        "Ask alice and 2 others again to review #12?"
    );
    assert!(asking.shown("unsure").contains("not looked at again"));
    let (a, b) = (format!("a{long}"), format!("b{long}"));
    asking_people(&asking, &[(&a, "APPROVED"), (&b, "APPROVED")]);
    asking.again().answers(20, "");
    assert_eq!(
        asking.shown("title"),
        format!("Ask a{long} and 1 other again to review #12?")
    );
    assert_eq!(asking.card(12)["closed"], json!(false));
    let head = asking.goal.tip("pefleet/a");
    asking.reviewed_by(12, &[said_by("alice", "APPROVED", &head, 1)]);
    asking.again().answers(0, "");
    asking.closed("", 12);
    asking.requests("");
}

#[test]
fn github_ask_again_fits_into_a_card() {
    let mut asking = Asking::left_behind("APPROVED");
    let many: Vec<Value> = (10..=22)
        .map(|i| {
            said_by(
                &format!("{}{i}", "l".repeat(37)),
                "CHANGES_REQUESTED",
                &asking.old,
                1,
            )
        })
        .collect();
    asking.reviewed_by(12, &many);
    for i in 1..=12 {
        asking.push_to_12(&format!("EVIL{i}\u{1b} {}", "x".repeat(200)));
    }
    asking.behind(|behind| {
        let reviews = behind["reviews"]["nodes"].as_array().unwrap();
        let threads: Vec<Value> = reviews
            .iter()
            .map(|review| {
                let one = json!({"nodes": [{"author": {"login": review["author"]["login"]}}]});
                json!({"isResolved": false, "start": one, "end": one})
            })
            .collect();
        behind["reviewThreads"] = json!({"nodes": threads});
    });
    asking.twice().answers(20, "");
    let about = asking.shown("about");
    assert!(about.contains("And 5 more."), "{about}");
    let listed = about
        .lines()
        .filter(|line| line.starts_with("- ") && line.contains(" EVIL"));
    assert_eq!(listed.count(), 10, "{about}");
    assert!(about.contains("12 commits ago"), "{about}");
    assert!(!about.contains('\u{1b}'));
}

#[test]
fn github_ask_again_about_a_branch_that_was_rewritten() {
    let asking = Asking::left_behind("APPROVED");
    asking
        .goal
        .git_in("a", &["commit", "-q", "--amend", "-m", "rewritten"]);
    asking.push();
    asking.twice().answers(20, "");
    assert!(
        asking
            .shown("about")
            .contains("The branch was rewritten since then.")
    );
    assert!(!asking.shown("about").contains("Commits since"));
    asking
        .goal
        .change_pull(12, "headRefOid", json!("d".repeat(40)));
    asking.again().answers(0, "");
    asking.again();
    assert!(
        asking
            .shown("about")
            .contains("an unknown number of commits ago")
    );
}

#[test]
fn github_ask_again_about_another_commit_with_another_card() {
    let mut asking = Asking::left_behind_and_asked("APPROVED");
    asking.push_to_12("Another one");
    asking.checks(&[check_run("a", None)]);
    asking.again().answers(0, "");
    asking.closed("", 12);
    asking.again().answers(0, "");
    asking.cards_written(1);
    asking.checks(&[]);
    asking.again().answers(20, "");
    asking.cards_written(2);
    // Too late: nobody has read the answer before the next push.
    let was = asking.goal.tip("pefleet/a");
    asking.card_says("yes", "");
    asking.push_to_12("One more");
    asking.again().answers(0, "");
    asking.requests("");
    asking.closed(
        "Asked nobody: #12 has other commits than the question. There will be a new one.",
        12,
    );
    asking.again().answers(20, "");
    let unused = format!(
        "Your last answer was about {}, so it was not used.",
        &was[..7]
    );
    assert!(asking.shown("about").contains(&unused));
    asking.card_says("yes", "");
    asking.again();
    asking.requests("alice");
}

#[test]
fn github_ask_again_understands_only_yes_and_no() {
    let mut asking = Asking::left_behind_and_asked("APPROVED");
    asking.card_says("text", "yes, but only bob");
    asking.again().answers(0, "");
    asking.requests("");
    asking.closed(
        "Asked nobody: I understand only y and n. Ask on GitHub, or wait for another commit on #12.",
        12,
    );
    asking.again().answers(0, "");
    asking.push_to_12("more");
    asking.twice().answers(20, "");
    asking.card_says("yes", "");
    asking.stub("cards-stop", "");
    asking.again().answers(30, "newer answer");
    asking.requests("");
    asking.again().answers(0, "");
    asking.requests("");
}

#[test]
fn github_ask_again_if_the_queue_cannot_be_read_or_the_goal_is_done() {
    let mut asking = Asking::left_behind_and_asked("APPROVED");
    asking.card_says("yes", "");
    asking.stub("cards-fit", "null");
    asking.again().answers(30, "");
    asking.requests("");
    asking.stub("cards-fit", "\"over\"");
    asking.again().answers(0, "");
    asking.requests("");
    asking.closed("Asked nobody, because the goal is done.", 12);
    asking.unstub("cards-fit");
    asking.push_to_12("more");
    asking.twice().answers(20, "");
    asking.card_says("yes", "");
    asking.unstub("gh-calls.log");
    asking.set("PEFLEET_GOAL_STATUS", Some("done"));
    asking.again().answers(0, "");
    assert_eq!(asking.goal.gh_calls(""), 0);
    asking.closed("Asked nobody, because the goal is done.", 12);
    asking.set("PEFLEET_GITHUB_ASK_AGAIN", Some("1"));
    asking.again().answers(0, "");
    assert_eq!(asking.goal.gh_calls(""), 0);
}

#[test]
fn github_ask_again_if_an_answer_gets_lost() {
    let asking = Asking::left_behind_and_asked("APPROVED");
    asking.card_says("yes", "");
    asking.stub("gh-again", "odd");
    asking.again().answers(30, "there are errors");
    asking.stub("gh-again", "limit");
    asking.again().answers(30, "");
    asking.stub("gh-again", "lost");
    asking.again().answers(30, "unexpected EOF");
    asking.requests("alice alice alice");
    asking.again().answers(0, "");
    asking.requests("alice alice alice");
    asking.closed("alice was asked or has answered already.", 12);
}

#[test]
fn github_ask_again_if_github_refuses() {
    let mut asking = Asking::left_behind("APPROVED");
    let old = asking.old.clone();
    let both = [
        said_by("alice", "APPROVED", &old, 1),
        said_by("bob", "APPROVED", &old, 1),
    ];
    asking.reviewed_by(12, &both);
    asking.push_to_12("more");
    asking.twice().answers(20, "");
    asking.card_says("yes", "");
    asking.stub("gh-again", "U_alice");
    // pefleet passes on a 20 only after a 0, and the question was one.
    asking.again().answers(0, "");
    asking.requests("alice bob");
    asking.closed(
        "Asked bob for another review of #12. GitHub did not let me ask alice.",
        12,
    );
    let said = asking.again().answers(20, "");
    assert_eq!(
        said.out,
        "GitHub did not let me ask alice again on #12. Ask there yourself\n"
    );
    asking.again().answers(0, "");
    asking.requests("alice bob");
}

/// alice was asked, and then GitHub had no time for bob, in this way
fn half_answered(how: &str) -> Asking {
    let mut asking = Asking::left_behind("APPROVED");
    let old = asking.old.clone();
    let both = [
        said_by("alice", "APPROVED", &old, 1),
        said_by("bob", "APPROVED", &old, 1),
    ];
    asking.reviewed_by(12, &both);
    asking.push_to_12("more");
    asking.twice().answers(20, "");
    asking.card_says("yes", "");
    asking.stub("gh-again", &format!("{how} U_bob"));
    asking.again().answers(30, "cannot ask GitHub");
    asking.requests("alice bob");
    asking
}

#[test]
fn github_ask_again_after_half_an_answer() {
    let mut asking = half_answered("limit");
    asking.again().answers(30, "");
    asking.requests("alice bob bob");
    asking.unstub("gh-again");
    asking.again().answers(0, "");
    asking.closed("Asked alice and bob for another review of #12.", 12);
    asking.push_to_12("other");
    let old = asking.old.clone();
    let both = [
        said_by("alice", "APPROVED", &old, 1),
        said_by("bob", "APPROVED", &old, 1),
    ];
    asking.reviewed_by(12, &both);
    asking.twice().answers(20, "");
    assert!(!asking.shown("about").contains("Your last answer"));
    // The first one is refused, and the second one has to wait.
    asking.card_says("yes", "");
    asking.stub("gh-again", "U_alice");
    let (users, away) = (asking.goal.stub("gh-users.json"), asking.goal.path("users"));
    fs::rename(&users, &away).unwrap();
    asking.again().answers(30, "");
    fs::rename(&away, &users).unwrap();
    asking.again().answers(0, "");
    asking.closed(
        "Asked bob for another review of #12. GitHub did not let me ask alice.",
        12,
    );
    asking.again().answers(20, "did not let me ask alice");
}

#[test]
fn github_ask_again_says_who_was_asked_before_it_was_too_late() {
    let mut asking = half_answered("odd");
    let now = "Asked alice for another review of #12, and then nobody else";
    let (was, notes) = (asking.goal.path("was"), asking.goal.path("notes"));
    copy_over(&asking.goal.stub(""), &was);
    fs::copy(asking.kept(), &notes).unwrap();
    let as_before = |asking: &Asking| {
        copy_over(&was, &asking.goal.stub(""));
        fs::copy(&notes, asking.kept()).unwrap();
    };
    asking.card_says("text", "stop");
    asking.again().answers(0, "");
    asking.closed(
        &format!(
            "{now}: I understand only y and n. Ask on GitHub, or wait for another commit on #12."
        ),
        12,
    );
    as_before(&asking);
    asking.goal.change_pull(12, "state", json!("MERGED"));
    asking.again().answers(0, "");
    asking.closed(&format!("{now}, because #12 is not open any more."), 12);
    as_before(&asking);
    asking.push_to_12("other");
    asking.again().answers(0, "");
    asking.closed(
        &format!("{now}: #12 has other commits than the question. There will be a new one."),
        12,
    );
    asking.again();
    assert!(!asking.shown("about").contains("Your last answer"));
    as_before(&asking);
    asking.set("PEFLEET_GOAL_STATUS", Some("done"));
    asking.again().answers(0, "");
    asking.closed(&format!("{now}, because the goal is done."), 12);
    asking.requests("alice bob");
}

/// The notes with the name of the card replaced
fn rename_in_notes(asking: &Asking, name: &str) {
    let text = fs::read_to_string(asking.kept()).unwrap();
    let start = text.find("ask12-").unwrap();
    let old = &text[start..start + "ask12-".len() + 8];
    fs::write(asking.kept(), text.replace(old, name)).unwrap();
}

#[test]
fn github_ask_again_if_the_goal_has_begun_again() {
    let mut asking = Asking::left_behind_and_asked("APPROVED");
    let old = asking.the_card(12);
    let base = asking.goal.tip("pefleet/a");
    asking.set("PEFLEET_GOAL_BASE", Some(&base));
    rename_in_notes(&asking, "ask12-00000000");
    let zeros = asking.goal.stub("cards/ask12-00000000.json");
    fs::rename(&old, &zeros).unwrap();
    asking.twice().answers(20, "");
    assert_eq!(read(&zeros)["closed"], json!(true));
    let all = cards(&asking.goal.stub("cards"));
    let open = all
        .iter()
        .filter(|card| read(card)["closed"] == json!(false));
    assert_eq!(open.count(), 1);
    // The note names the card of another goal.
    let mut other = read(&zeros);
    other["with"] = json!("b");
    other["closed"] = json!(false);
    let ones = asking.goal.stub("cards/ask12-11111111.json");
    fs::write(&ones, other.to_string()).unwrap();
    rename_in_notes(&asking, "ask12-11111111");
    asking.again();
    assert_eq!(read(&ones)["closed"], json!(false));
}

/// The stand-in for pefleet, called as a person would
fn fake_cards(asking: &Asking, args: &[&str]) {
    let mut cards = command(root().join("tests/fake-cards"));
    cards
        .arg("card")
        .args(args)
        .env("STUB", asking.goal.stub(""));
    Said::of(&mut cards);
}

#[test]
fn github_ask_again_goes_on_after_a_crash() {
    let asking = Asking::left_behind_and_asked("APPROVED");
    // Before the card was there, and after it
    fs::remove_file(asking.the_card(12)).unwrap();
    let mut notes = read(&asking.kept());
    for entry in notes.as_object_mut().unwrap().values_mut() {
        entry["card"]["asked"] = json!(false);
    }
    let unasked = format!("{notes}\n");
    fs::write(asking.kept(), &unasked).unwrap();
    asking.again().answers(20, "");
    assert_eq!(asking.card(12)["closed"], json!(false));
    fs::write(asking.kept(), &unasked).unwrap();
    asking.again().answers(20, "");
    let notes = read(&asking.kept());
    let asked = notes
        .as_object()
        .unwrap()
        .values()
        .map(|entry| &entry["card"]["asked"]);
    assert_eq!(asked.collect::<Vec<_>>(), [&json!(true)]);
    // Without the notes, there is still only one card, and a yes to it counts for nothing.
    for bad in ["", "[]", r#"{"x": {"card": 1}}"#] {
        fs::write(asking.kept(), format!("{bad}\n")).unwrap();
        asking.twice().answers(20, "");
        asking.the_card(12);
    }
    fs::remove_file(asking.kept()).unwrap();
    asking.card_says("yes", "");
    asking.again().answers(0, "");
    asking.requests("");
    asking.closed(
        "Asked nobody, because the notes about this question are gone. There will be a new one.",
        12,
    );
    // Somebody has closed it.
    asking.again().answers(20, "");
    let name = file_name(&asking.the_card(12))
        .trim_end_matches(".json")
        .to_string();
    fake_cards(&asking, &["--close", &name]);
    asking.again().answers(0, "");
    asking.again().answers(0, "");
    asking.requests("");
    asking.stub("cards-down", "");
    asking.again().answers(1, "the cards are locked");
}

#[test]
fn github_ask_again_without_a_card() {
    let mut asking = Asking::left_behind("APPROVED");
    asking.set("PEFLEET_GITHUB_ASK_AGAIN", Some("yes"));
    asking.again().answers(1, "has to be 0 or 1");
    asking.set("PEFLEET_GITHUB_ASK_AGAIN", Some("1"));
    asking.push_to_12("more");
    asking.checks(&[check_run("a", None)]);
    asking.twice().answers(0, "");
    asking.requests("");
    asking.checks(&[]);
    asking.again().answers(0, "");
    asking.requests("alice");
    asking.behind(|behind| {
        behind.as_object_mut().unwrap().remove("reviewRequests");
    });
    asking.again().answers(0, "");
    asking.requests("alice");
    assert!(!asking.wrote_a_card());
    // Whoever waits for an answer on GitHub is not asked unseen.
    let old = asking.old.clone();
    let three = [
        said_by("alice", "APPROVED", &old, 1),
        said_by("bob", "CHANGES_REQUESTED", &old, 1),
        said_by("carol", "APPROVED", &old, 1),
    ];
    asking.reviewed_by(12, &three);
    asking.push_to_12("other");
    let one = |resolved: bool, start: &str, end: &str| {
        let by = |login: &str| json!({"nodes": [{"author": {"login": login}}]});
        json!({"isResolved": resolved, "start": by(start), "end": by(end)})
    };
    let none = json!({"isResolved": false, "start": {"nodes": []}, "end": {"nodes": []}});
    let review_threads = json!({"nodes": [one(false, "bob", "bob"), one(true, "carol", "carol"), one(false, "carol", "ada"), none]});
    asking.behind(|behind| behind["reviewThreads"] = review_threads);
    asking.twice().answers(20, "");
    asking.requests("alice alice carol");
    assert_eq!(asking.shown("title"), "Ask bob again to review #12?");
    assert!(
        asking
            .shown("unsure")
            .contains("1 thread of bob has no answer yet.")
    );
    // Switched on while there is a card
    asking.behind(|behind| {
        behind.as_object_mut().unwrap().remove("reviewThreads");
    });
    asking.again().answers(0, "");
    asking.requests("alice alice carol bob");
    asking.closed("", 12);
}

#[test]
fn github_ask_again_about_several_pull_requests() {
    let mut asking = Asking::goal();
    let old = asking.old.clone();
    asking.goal.git(&["branch", "pefleet/a-1", "pefleet/a"]);
    asking.goal.pull("pefleet/a-1", 11, "OPEN");
    asking.goal.pull("pefleet/a", 12, "OPEN");
    asking.goal.write_prs();
    let users = json!([{"id": "U_alice", "login": "alice"}]);
    fs::write(asking.goal.stub("gh-users.json"), users.to_string()).unwrap();
    asking.push_to_12("more");
    for n in [11, 12] {
        asking
            .goal
            .change_pull(n, "headRefOid", json!(asking.goal.tip("pefleet/a")));
        asking.reviewed_by(n, &[said_by("alice", "APPROVED", &old, 1)]);
    }
    asking
        .twice()
        .answers(20, "another review of #11 and #12 waits");
    asking.cards_written(2);
    // Merged, and then gone from the list
    asking.goal.change_pull(11, "state", json!("MERGED"));
    asking.again().answers(20, "review of #12 waits");
    asking.closed("", 11);
    asking.card_says("yes", "");
    fs::write(asking.goal.state("prs.json"), "[]\n").unwrap();
    asking.again().answers(0, "");
    asking.closed("Asked nobody, because #12 is not open any more.", 12);
    asking.requests("");
    assert_eq!(fs::read_to_string(asking.kept()).unwrap().trim_end(), "{}");
}

#[test]
fn github_ask_again_with_unexpected_answers() {
    let asking = Asking::goal();
    asking.goal.pull("pefleet/a", 1, "OPEN");
    asking.goal.write_prs();
    let answers = [
        r#"{"data":{"viewer":{"login":"ada"},"resource":{"number":1,"state":"OPEN","id":"x","headRefOid":"h"}}}"#.to_string(),
        r#"{"data":{"resource":{"number":1,"state":"MERGED"}},"errors":[{"message":"x"}]}"#.to_string(),
    ];
    asking.goal.nonsense(ASK_AGAIN, &answers);
}

// --- With the comments of github/comments ---

#[test]
fn github_ask_again_leaves_out_whose_comments_are_dealt_with() {
    let asking =
        Asking::left_behind_with_comments(&[thread("T1", &[says_on("C1", "alice", "EVIL wish")])]);
    let said = asking.twice().answers(0, "");
    assert_eq!(said.out, "");
    assert!(!asking.wrote_a_card());
    // The others are still asked about.
    let old = asking.old.clone();
    let both = [
        said_by("alice", "CHANGES_REQUESTED", &old, 1),
        said_by("bob", "CHANGES_REQUESTED", &old, 1),
    ];
    asking.reviewed_by(12, &both);
    asking.again().answers(20, "");
    assert_eq!(asking.shown("title"), "Ask bob again to review #12?");
    asking.reviewed_by(12, &[said_by("alice", "CHANGES_REQUESTED", &old, 1)]);
    asking.again().answers(0, "");
    asking.closed("", 12);
    // Dealt with, so that the question comes back without another commit
    talk(&asking.goal, |talk| {
        let comment = talk["threads"][0]["comments"][0].take();
        talk["threads"][0]["comments"][0] = seen(comment);
    });
    asking.again().answers(20, "");
    assert_eq!(asking.shown("title"), "Ask alice again to review #12?");
}

#[test]
fn github_ask_again_closes_the_card_if_there_are_comments_now() {
    let asking = Asking::left_behind_with_comments(&[]);
    asking.twice().answers(20, "");
    let wish = |id: &str| json!([says_on(id, "alice", "wish")]);
    talk(&asking.goal, |talk| talk["comments"] = wish("K1"));
    asking.again().answers(0, "");
    asking.closed("", 12);
    asking.requests("");
    talk(&asking.goal, |talk| talk["comments"] = json!([]));
    asking.again().answers(20, "");
    // Ended right after it has closed the card, before it noted that. That is no answer of the person.
    talk(&asking.goal, |talk| talk["comments"] = wish("K3"));
    let mut notes = read(&asking.kept());
    for entry in notes.as_object_mut().unwrap().values_mut() {
        entry["card"]["asked"] = json!(false);
    }
    fs::write(asking.kept(), format!("{notes}\n")).unwrap();
    let name = file_name(&asking.the_card(12))
        .trim_end_matches(".json")
        .to_string();
    fake_cards(&asking, &["--close", &name]);
    asking.closed("", 12);
    asking.again().answers(0, "");
    talk(&asking.goal, |talk| talk["comments"] = json!([]));
    asking.again().answers(20, "");
    // A yes that was given before the next look stands.
    talk(&asking.goal, |talk| talk["comments"] = wish("K2"));
    asking.card_says("yes", "");
    asking.again().answers(0, "");
    asking.requests("alice");
    asking.closed("Asked alice for another review of #12.", 12);
}

#[test]
fn github_ask_again_without_a_card_leaves_out_the_same_people() {
    let mut asking =
        Asking::left_behind_with_comments(&[thread("T1", &[says_on("C1", "alice", "wish")])]);
    asking.set("PEFLEET_GITHUB_ASK_AGAIN", Some("1"));
    let old = asking.old.clone();
    let both = [
        said_by("alice", "CHANGES_REQUESTED", &old, 1),
        said_by("bob", "CHANGES_REQUESTED", &old, 1),
    ];
    asking.reviewed_by(12, &both);
    asking.twice().answers(0, "");
    asking.requests("bob");
    talk(&asking.goal, |talk| {
        talk["threads"][0]["isResolved"] = json!(true)
    });
    asking.again().answers(0, "");
    asking.requests("bob alice");
}

#[test]
fn github_ask_again_if_nobody_deals_with_the_comments() {
    let mut asking = Asking::left_behind_with_comments(&[thread(
        "T1",
        &[
            says_on("C1", "eve", "wish"),
            seen(says_on("C2", "alice", "wish")),
        ],
    )]);
    asking.twice().answers(20, "");
    talk(&asking.goal, |talk| {
        talk["threads"][0]["comments"][1]["reactionGroups"] = json!([])
    });
    asking.again().answers(0, "");
    // Nobody is listed, the watcher has not looked at this goal, or only at an earlier one with its ID
    asking.set("PEFLEET_GITHUB_COMMENT_PEOPLE", Some(""));
    asking.again().answers(20, "");
    asking.set("PEFLEET_GITHUB_COMMENT_PEOPLE", Some(PEOPLE));
    asking.again().answers(0, "");
    let note = asking.goal.path("home/proposals/goals/a.json");
    let away = asking.goal.path("note");
    fs::rename(&note, &away).unwrap();
    asking.again().answers(20, "");
    let mut other = read(&away);
    other["base"] = json!("x");
    fs::write(&note, other.to_string()).unwrap();
    asking.again().answers(20, "");
    fs::rename(&away, &note).unwrap();
    asking.again().answers(0, "");
}

#[test]
fn github_ask_again_if_the_comments_cannot_be_read() {
    let mut asking = Asking::left_behind_with_comments(&[]);
    asking.twice().answers(20, "");
    talk(&asking.goal, |talk| {
        talk["comments"] = copies(&json!([says_on("K1", "alice", "wish")]), 3, "K");
        talk["pushed"] = json!(true);
    });
    asking.again().answers(30, "somebody pushed");
    assert_eq!(asking.card(12)["closed"], json!(false));
    talk(&asking.goal, |talk| {
        talk["pushed"] = json!(false);
        talk["comments"] = copies(&talk["comments"], 21, "K");
    });
    asking.again().answers(20, "waits in pefleet inbox");
    asking.set("PEFLEET_GITHUB_COMMENT_PEOPLE", Some("alice"));
    asking.again().answers(1, "has to be IDs");
}

// --- What older versions have kept ---

/// `ask-again.json` as the script wrote it, after alice and carol were left behind at pull request 12 and the card about
/// them was written. Only the commits and the name of the card differ from test to test.
const KEPT_WITH_A_CARD: &str = r#"{"https://github.invalid/pull/12":{"number":12,"name":"NAME","head":"HEAD","handled":[],"sent":[],"denied":[],"refused":[],"ready":false,"unused":"","card":{"asked":true,"head":"HEAD","people":[{"id":"U_alice","login":"alice"},{"id":"U_carol","login":"carol"}],"text":{"title":"Ask alice and carol again to review #12?","about":"https://github.invalid/pull/12\n\nalice approved OLD7 on 2026-01-01, 1 commit ago.\ncarol approved OLD7 on 2026-01-01, 1 commit ago.\n\nCommits since then, the newest first:\n- HEAD7 Fix the list","decide":"y asks alice and carol for another review of #12 at HEAD7, on GitHub and with your login. n asks nobody until there is another commit. A text asks nobody either. After a y, github/mergeable says no to a merge until alice and carol have answered.","recommend":"No opinion: the approval of alice and carol still stands on GitHub, but not for what came after it. Ask if they should see that before the merge.","unsure":"No check has failed or is running, but no program has read whether the commits deal with the review."}}}}
"#;

/// The same, after the person said yes: alice was asked, and GitHub did not let the script ask carol.
const KEPT_AFTER_A_YES: &str = r#"{"https://github.invalid/pull/12":{"number":12,"name":"NAME","head":"HEAD","handled":["U_alice","U_carol"],"sent":["alice"],"denied":["carol"],"refused":["carol"],"ready":true,"unused":"","card":null}}
"#;

/// alice and carol have approved the commit before the last one of pull request 12, and the script has kept this about it.
/// Returns the name of the card.
fn kept_by_the_script(kept: &str) -> (Asking, String) {
    let mut asking = Asking::left_behind("APPROVED");
    let old = asking.old.clone();
    let both = [
        said_by("alice", "APPROVED", &old, 1),
        said_by("carol", "APPROVED", &old, 1),
    ];
    asking.reviewed_by(12, &both);
    asking.push_to_12("Fix the list");
    let head = asking.goal.tip("pefleet/a");
    let mut git = command("git");
    git.args(["hash-object", "--stdin"])
        .current_dir(asking.goal.worktree());
    let question = format!(
        "a\n{}\nhttps://github.invalid/pull/12\n",
        asking.goal.base()
    );
    let hash = Said::with_input(&mut git, question.as_bytes()).out;
    let name = format!("ask12-{}", &hash[..8]);
    let kept = kept
        .replace("NAME", &name)
        .replace("HEAD7", &head[..7])
        .replace("HEAD", &head)
        .replace("OLD7", &old[..7]);
    fs::write(asking.kept(), kept).unwrap();
    (asking, name)
}

/// pefleet can be updated while a goal waits at the gate.
#[test]
fn github_ask_again_understands_what_the_script_has_kept() {
    // Nobody who was asked, or whom GitHub refused, is asked again, also after alice has taken the request back.
    let (asking, _) = kept_by_the_script(KEPT_AFTER_A_YES);
    let said = asking.again().answers(20, "");
    assert_eq!(
        said.out,
        "GitHub did not let me ask carol again on #12. Ask there yourself\n"
    );
    asking.again().answers(0, "");
    asking.again().answers(0, "");
    asking.requests("");
    assert!(!asking.wrote_a_card());

    // The card that the script wrote is the one that the person answers, and each is asked once.
    let (asking, name) = kept_by_the_script(KEPT_WITH_A_CARD);
    let kept = read(&asking.kept());
    let text = &kept["https://github.invalid/pull/12"]["card"]["text"];
    let card = json!({"to": "github/ask-again", "with": "a", "card": text, "answers": [], "closed": false});
    fs::create_dir_all(asking.goal.stub("cards")).unwrap();
    fs::write(
        asking.goal.stub(&format!("cards/{name}.json")),
        card.to_string(),
    )
    .unwrap();
    asking.again().answers(20, "waits in pefleet inbox");
    asking.cards_written(0);
    asking.card_says("yes", "");
    asking.again().answers(0, "");
    asking.requests("alice carol");
    asking.closed("Asked alice and carol for another review of #12.", 12);
    asking.again().answers(0, "");
    asking.again().answers(0, "");
    asking.requests("alice carol");
    asking.cards_written(0);
}
