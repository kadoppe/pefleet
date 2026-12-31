//! `pefleet card --ask`: the worker of a goal at a gate writes the card that is missing there

use std::fs;

use serde_json::{Value, json};

use crate::common::{read, root, write};
use crate::follow;
use crate::inbox::{
    TITLE, answer_in_the_file, goal_at_gate, say_yes, the_card, waiting_daemon,
    write_as_the_request_says, write_card,
};
use crate::scene::{Scene, play, play_on_one_terminal};

const NEW_WORKER: &str = "PEFLEET_ERRAND_NEW_WORKER";

fn tip(s: &Scene) -> String {
    s.tip("pefleet/search").trim().to_string()
}

/// The result of every errand so far
fn results(s: &Scene, id: &str) -> Vec<Value> {
    let errands = s.goal(id)["errands"].as_array().cloned();
    let errands = errands.unwrap_or_default().into_iter();
    errands.map(|errand| errand["result"].clone()).collect()
}

/// The worker of `search`, at the gate `look`, has got the errand and goes on working.
fn asked(s: &mut Scene) {
    goal_at_gate(s);
    s.behave("search", "working");
    s.run("card --ask search");
    s.run("tick");
    assert_eq!(s.goal("search")["errand"]["kind"], "card", "{}", s.log());
}

/// Goals without a worktree at their only gate
fn goals_at_gate(s: &mut Scene, ids: &[&str]) {
    s.steps(&json!([{"name": "impl", "prompt": "I"}, {"name": "look", "type": "gate"}]));
    for id in ids {
        s.run(&format!("add {id} A --steps-file steps.json"));
    }
    for _ in 0..4 {
        s.run("tick");
    }
    for id in ids {
        assert_eq!(s.status(id), "gate", "{}", s.log());
        s.behave(id, "working");
    }
}

#[test]
fn the_worker_writes_the_card_that_is_missing_and_the_gate_stays_shut() {
    play(|s| {
        goal_at_gate(s);
        let notices = s.notices();
        s.behave("search", "working");
        let said = s.run("card --ask search");
        assert!(
            said.contains("asked for 1 card. At most 2 errands run at the same time\n"),
            "{said}"
        );
        assert!(said.contains("no daemon is running"), "{said}");
        let shown = s.run("inbox");
        assert!(
            shown.contains("No card yet. It was asked for ") && shown.contains("Start one: "),
            "{shown}"
        );
        assert!(s.run("list").contains("a card was asked for"));
        let said = s.run("card --ask search");
        assert!(said.contains("1 card asked for before\n"), "{said}");

        s.run("tick");
        assert_eq!(s.opened(), 1);
        assert_eq!(s.step("search"), "2/3 look");
        let request = s.last_request("search");
        for what in [
            "waits for a person at the gate `look`",
            "After a yes, it waits at the gate `again`.",
            "Change nothing in it. Do not commit, do not push",
        ] {
            assert!(request.contains(what), "no {what:?} in\n{request}");
        }
        // It is the person who decides, so the goal stays in their list.
        let shown = s.run("inbox");
        assert!(shown.contains("\n1 needs you\n"), "{shown}");
        assert!(
            shown.contains("No card yet. The worker has been writing it for "),
            "{shown}"
        );
        assert!(s.run("list").contains("its worker writes the card"));
        let refused = s.refused("approve search");
        assert!(
            refused.contains("is writing the card for this gate"),
            "{refused}"
        );

        // Without the card, the errand is not done.
        s.finish("search");
        s.run("tick");
        assert!(s.goal("search")["errand"].is_object(), "{}", s.log());
        assert!(
            s.last_request("search")
                .contains("there is no card for the gate look"),
            "{}",
            s.last_request("search")
        );
        s.run_script(
            &format!("pefleet card --goal search --commit {} card.json", {
                write_card(s, TITLE);
                tip(s)
            }),
            &[],
        );
        s.finish("search");
        s.run("tick");
        assert_eq!(results(s, "search"), ["done"], "{}", s.log());
        assert_eq!(s.step("search"), "2/3 look");
        assert_eq!(s.notices(), notices, "nobody has to do anything");
        let shown = s.run("inbox");
        assert!(shown.contains(TITLE), "{shown}");
        assert!(
            shown.contains("Written by the worker of search, not by whoever looks after"),
            "{shown}"
        );
        assert!(!shown.contains("No card"), "{shown}");
        let refused = s.refused("card --ask search");
        assert!(refused.contains("there is a card already"), "{refused}");
        assert_eq!(
            s.run("card --ask --all"),
            "every goal at a gate has a card\n"
        );
        s.run("approve search");
        assert_eq!(s.step("search"), "3/3 again");
    });
}

fn check_card_writing(request: &str) {
    let cards = read(&root().join("claude-plugin/skills/operate/cards.md"));
    let writing = cards.split_once("## Writing a card").unwrap().1;
    let writing = writing.split_once("A goal can come").unwrap().0;
    let form = request.split_once("It is for somebody").unwrap().1;
    let form = form.split_once("\nCARD\n").unwrap().0;
    for text in [writing, form] {
        let lower = text.to_lowercase();
        for instruction in ["start with an example", "lead with an example"] {
            assert!(!lower.contains(instruction), "{instruction}");
        }
        assert!(text.contains("including declining or waiting"));
    }
    // Workers and operators can be installed separately. Both need the complete advice.
    let advice = |text: &str| {
        let (_, rest) = text.split_once("Lead with the decision").unwrap();
        let (rules, _) = rest
            .split_once("Recheck each reference after edits.")
            .unwrap();
        rules.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let rules = advice(form);
    assert_eq!(rules, advice(writing));
    let (lead, _) = rules.split_once("then the strongest evidence").unwrap();
    for phrase in [
        "title and first sentence of `about` without the chat",
        "who does what, where and when",
        "app, command, view or device",
        "sender, recipient and trigger",
        "misunderstanding that could change the decision",
        "unfamiliar terms by their effect",
        "only facts that affect the choice",
    ] {
        assert!(lead.contains(phrase), "missing {phrase}");
    }
    for phrase in [
        "yes or no alone",
        "independent decisions",
        "file and symbol or lines",
        "what to verify",
        "in the order of `more`",
        "cost of waiting",
        "local tests, CI",
        "what yes changes",
        "current app or command",
        "what stays unresolved",
        "unsupported environments up front",
        "actual request or observed events",
        "who did what to which item and what happened",
        "Never invent dialogue",
        "imply an invented history",
        "repeat a rejected illustration",
        "Omit examples when the facts suffice",
        "materially clarifies a choice",
        "specific and label it hypothetical",
        "who saves the answer",
        "who collects it",
        "who acts",
        "who gets a warning",
        "reader's language",
        "every product name, pefleet command, subcommand, feature name and UI label",
        "exactly as displayed, including case",
        "inbox",
        "pefleet monitor status",
        "Planned intake",
        "Last collected",
        "After every edit",
        "against the source",
    ] {
        assert!(rules.contains(phrase), "missing {phrase}");
    }
}

#[test]
fn a_new_project_gets_the_card_writing_rules_without_custom_instructions() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.run("tick");
        check_card_writing(&s.last_request("a"));
    });
}

#[test]
fn what_the_request_says_is_all_that_the_worker_needs() {
    play_on_one_terminal(|s| {
        asked(s);
        let request = s.last_request("search");
        assert!(request.contains("Say when evidence is missing"));
        check_card_writing(&request);
        assert_eq!(
            write_as_the_request_says(s, &tip(s)),
            format!("card \"{TITLE}\" is ready for the gate look\n")
        );
        assert_eq!(the_card(s).1["worker"], "search");
        s.finish("search");
        s.run("tick");
        assert_eq!(results(s, "search"), ["done"], "{}", s.log());
        // Whoever looks after the queue hears of an answer at once, because the worker waits for none.
        s.run("wait --timeout-min 0");
        answer_in_the_file(s);
        let said = s.run("wait --timeout-min 0");
        assert!(said.contains("search has an answer"), "{said}");
        // An answer that nobody has read must not get lost.
        let refused = s.refused("card --ask search");
        assert!(refused.contains("its card has been answered"), "{refused}");
    });
}

#[test]
fn if_the_worker_is_gone_a_new_one_writes_the_card_if_that_is_allowed() {
    play(|s| {
        goal_at_gate(s);
        s.worker_exits("search");
        let refused = s.refused("card --ask search");
        assert!(
            refused.contains("its worker is gone. With PEFLEET_ERRAND_NEW_WORKER=1"),
            "{refused}"
        );
        assert!(s.goal("search")["card_wish"].is_null());

        s.set(NEW_WORKER, "1");
        s.behave("search", "working");
        s.run("card --ask --all");
        s.run("tick");
        assert_eq!(s.opened(), 2, "{}", s.log());
        assert_eq!(s.step("search"), "2/3 look");
        let request = s.last_request("search");
        assert!(request.contains("You are a new worker"), "{request}");
        assert!(
            request.contains("> Include tags in the search"),
            "{request}"
        );
        write_as_the_request_says(s, &tip(s));
        s.finish("search");
        s.run("tick");
        assert_eq!(results(s, "search"), ["done"], "{}", s.log());
        assert!(s.run("inbox").contains(TITLE));
    });
}

#[test]
fn a_worker_that_goes_after_the_wish_leaves_a_reason() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        let notices = s.notices();
        s.run("card --ask search");
        s.worker_exits("search");
        s.run("tick");
        assert_eq!(s.notices(), notices + 1);
        let shown = s.run("inbox");
        assert!(
            shown.contains("The worker was asked for one, but: its worker is gone"),
            "{shown}"
        );
        assert!(s.run("list").contains("no card: its worker is gone"));
        // Nothing tries again by itself.
        s.set(NEW_WORKER, "1");
        s.run("tick");
        assert_eq!((s.opened(), s.notices()), (1, notices + 1));

        // It does not start beside the work of a person.
        write(&s.worktree("search").join("mine.txt"), "by hand");
        s.run("card --ask search");
        s.run("tick");
        assert_eq!(s.opened(), 1);
        assert!(s.run("list").contains("uncommitted changes (1)"));
    });
}

#[test]
fn all_cards_are_written_one_after_the_other_if_there_is_room_for_one_errand() {
    play_on_one_terminal(|s| {
        goals_at_gate(s, &["a", "b", "c"]);
        s.set("PEFLEET_MAX_ERRANDS", "1");
        write_card(s, "Is b right?");
        s.run("card --goal b card.json");
        let said = s.run("card --ask --all");
        assert!(
            said.contains("asked for 2 cards. At most 1 errand runs at the same time\n"),
            "{said}"
        );
        s.run("tick");
        let busy = |s: &Scene, id: &str| s.goal(id)["errand"].is_object();
        assert_eq!(
            [busy(s, "a"), busy(s, "b"), busy(s, "c")],
            [true, false, false],
            "{}",
            s.log()
        );
        s.run("tick");
        assert!(!busy(s, "c"));
        write_card(s, "Is a right?");
        s.run("card --goal a card.json");
        s.finish("a");
        s.run("tick");
        s.run("tick");
        assert!(!busy(s, "a") && busy(s, "c"), "{}", s.log());
        assert_eq!(results(s, "b"), [] as [Value; 0]);
    });
}

#[test]
fn only_whoever_looks_after_the_queue_asks() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        for line in [
            "card --ask",
            "card --ask search --all",
            "card --all",
            "card --ask search --from me",
            "card --ask search card.json",
        ] {
            assert!(s.refused(line).contains("usage: card"), "{line}");
        }
        assert!(s.refused("card --ask nothing").contains("no such goal"));
        s.run("add later A --after search");
        let refused = s.refused("card --ask later");
        assert!(refused.contains("is not waiting at a gate"), "{refused}");
        s.set("PEFLEET_MAX_ERRANDS", "0");
        let refused = s.refused("card --ask --all");
        assert!(refused.contains("PEFLEET_MAX_ERRANDS is 0"), "{refused}");
        s.set("PEFLEET_MAX_ERRANDS", "2");
        // The name of the transcript is the session of the worker.
        s.transcript("search");
        s.set("CLAUDE_CODE_SESSION_ID", "search");
        let refused = s.refused("card --ask --all");
        assert!(
            refused.contains("the session of the worker of search"),
            "{refused}"
        );
        assert!(s.goal("search")["card_wish"].is_null());
    });
}

#[test]
fn a_card_of_somebody_else_stays_and_ends_the_errand() {
    play_on_one_terminal(|s| {
        asked(s);
        // Whoever looks after the queue was faster.
        s.set("CLAUDE_CODE_SESSION_ID", "other");
        write_card(s, "Read and tried");
        let write_it = format!("card --goal search --commit {} card.json", tip(s));
        s.run(&write_it);
        s.set("CLAUDE_CODE_SESSION_ID", "");
        write_card(s, TITLE);
        let refused = s.refused(&write_it);
        assert!(
            refused.contains("Leave that one, and declare completion"),
            "{refused}"
        );
        s.finish("search");
        s.run("tick");
        assert_eq!(results(s, "search"), ["done"], "{}", s.log());
        assert!(s.run("inbox").contains("Read and tried"));
    });
}

#[test]
fn a_wish_ends_with_a_card_or_the_gate() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        s.run("card --ask search");
        write_card(s, "Read and tried");
        s.run(&format!("card --goal search --commit {} card.json", tip(s)));
        let requests = s.prompts("search");
        s.run("tick");
        assert!(s.goal("search")["card_wish"].is_null(), "{}", s.log());
        assert_eq!(s.prompts("search"), requests);

        // A card about older work is only written again if somebody asks for that one.
        s.git("-C ../repo.worktrees/search commit -q --allow-empty -m more");
        let said = s.run("card --ask --all");
        assert!(said.contains("about older work: search."), "{said}");
        assert!(s.goal("search")["card_wish"].is_null());
        s.run("card --ask search");
        // The yes is for this gate, and the wish was too.
        s.run("approve search");
        assert_eq!(s.step("search"), "3/3 again");
        s.run("tick");
        assert!(s.goal("search")["card_wish"].is_null());
        assert_eq!(s.prompts("search"), requests);
    });
}

#[test]
fn a_commit_during_the_errand_is_announced_and_watchers_stay_away() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_WATCH_SECS", "0");
        s.extension("ci", "echo x >> \"$PEFLEET_HOME/looked\"; exit 0\n");
        s.extension("gate/ok", "echo x >> \"$PEFLEET_HOME/checked\"; exit 0\n");
        s.repository();
        s.steps(&json!([
            {"name": "impl", "prompt": "I"},
            {"name": "look", "type": "gate", "watch": ["ci"], "watch_checks": ["gate/ok"]},
        ]));
        s.run("add search 'Include tags in the search' --steps-file steps.json");
        s.behave("search", "commit:work.txt");
        s.run("tick");
        s.run("tick");
        let looked = || fs::read_to_string(s.home().join("looked")).unwrap_or_default();
        s.behave("search", "working");
        s.run("card --ask search");
        s.run("tick");
        assert_eq!(s.goal("search")["errand"]["kind"], "card", "{}", s.log());
        let before = looked();
        s.run("tick");
        assert_eq!(looked(), before);

        let notices = s.notices();
        let reached = s.goal("search")["reached"].clone();
        s.git("-C ../repo.worktrees/search commit -q --allow-empty -m more");
        write_card(s, TITLE);
        s.run(&format!("card --goal search --commit {} card.json", tip(s)));
        s.finish("search");
        s.run("tick");
        assert_eq!(results(s, "search"), ["done"], "{}", s.log());
        assert!(s.log().contains("its branch has moved from"), "{}", s.log());
        assert_eq!(s.notices(), notices + 1);
        assert_eq!(s.goal("search")["reached"], reached);
        assert!(
            !s.home().join("checked").exists(),
            "the checks are for repairs"
        );
    });
}

#[test]
fn a_yes_in_the_view_waits_until_the_card_is_there() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        s.behave("search", "working");
        let _daemon = waiting_daemon(s);
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("y yes");
        s.run("card --ask --all");
        view.wait_until_it_shows("The worker has been writing it for");
        view.wait_until_it_shows("card…");
        // The view says so before the worker has the request.
        s.wait_until("the errand is sent", || {
            s.goal("search")["errand"]["sent_at"].is_number()
        });
        write_as_the_request_says(s, &tip(s));
        s.finish("search");
        s.wait_until("the errand ends", || results(s, "search") == ["done"]);
        view.wait_until_it_shows("WHY NOW / EVIDENCE");
        say_yes(&mut view, "Next: again.");
        s.wait_until("the gate opens", || s.step("search") == "3/3 again");
    });
}

#[test]
fn a_rejection_does_not_wait_for_the_card() {
    play_on_one_terminal(|s| {
        asked(s);
        s.run("reject search 'Not yet'");
        assert_eq!(results(s, "search"), ["cancelled"], "{}", s.log());
        s.finish("search");
        s.run("tick");
        assert_eq!(s.step("search"), "1/3 impl");
        assert!(s.goal("search")["card_failed"].is_null());
    });
}

#[test]
fn a_commit_is_announced_once_also_if_the_errand_fails() {
    play_on_one_terminal(|s| {
        asked(s);
        s.git("-C ../repo.worktrees/search commit -q --allow-empty -m more");
        s.worker_exits("search");
        // git has no answer in the round in which the errand fails.
        s.before_git("refs/heads/pefleet/search", 1, "kill -KILL $$");
        s.run("tick");
        assert_eq!(results(s, "search"), ["failed"], "{}", s.log());
        s.run("tick");
        s.run("tick");
        let log = s.log();
        assert_eq!(log.matches("its branch has moved from").count(), 1, "{log}");
        assert!(s.run("list").contains("its worker wrote no card: "));
    });
}

#[test]
fn a_yes_in_the_middle_of_a_round_comes_before_the_errand() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        // While the round looks whether there is a card
        let (from, to) = (s.dir().join("yes.json"), s.home().join("verdicts"));
        fs::create_dir_all(&to).unwrap();
        write_card(s, "Is it old?");
        s.run(&format!("card --goal search --commit {} card.json", tip(s)));
        s.git("-C ../repo.worktrees/search commit -q --allow-empty -m more");
        s.run("card --ask search");
        let verdict = json!({"goal": "search", "gate": "look", "since": s.goal("search")["gate_since"],
            "verdict": "approve", "source": "inbox", "commit": tip(s)});
        write(&from, &verdict.to_string());
        let action = format!("cp '{}' '{}/yes.json'", from.display(), to.display());
        s.before_git("refs/heads/pefleet/search", 1, &action);
        s.run("tick");
        assert_eq!(s.step("search"), "3/3 again", "{}", s.log());
        assert!(!s.log().contains("ERRAND"), "{}", s.log());
    });
}

#[test]
fn without_an_answer_of_git_nobody_writes_a_second_card() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        s.run("card --ask search");
        write_card(s, "Read and tried");
        s.run(&format!("card --goal search --commit {} card.json", tip(s)));
        s.before_git("refs/heads/pefleet/search", 1, "kill -KILL $$");
        s.run("tick");
        assert!(s.goal("search")["card_wish"]["tried_at"].is_number());
        assert!(!s.log().contains("ERRAND"), "{}", s.log());
        s.run("tick");
        assert!(s.goal("search")["card_wish"].is_null(), "{}", s.log());
        assert!(!s.log().contains("ERRAND"), "{}", s.log());
    });
}

#[test]
fn the_worker_does_not_replace_a_card_without_a_session() {
    play_on_one_terminal(|s| {
        asked(s);
        // It has no session, so nobody can tell who it was.
        write_card(s, "Read and tried");
        let write_it = format!("card --goal search --commit {} card.json", tip(s));
        s.run(&write_it);
        s.transcript("search");
        s.set("CLAUDE_CODE_SESSION_ID", "search");
        write_card(s, TITLE);
        let refused = s.refused(&write_it);
        assert!(refused.contains("Leave that one"), "{refused}");
        assert!(s.run("inbox").contains("Read and tried"));
    });
}

/// A gate that a follower gives to somebody else can have a card too, and stays where it was.
#[test]
fn a_follower_keeps_its_word_while_the_card_is_written() {
    play_on_one_terminal(|s| {
        follow::at_gate(s);
        s.set("PEFLEET_FOLLOW", "follow/x");
        follow::says(s, "others", "waits for a review by ben", &[]);
        s.run("tick");
        assert!(s.run("inbox").contains("Not yours at the moment:"));
        s.behave("a", "working");
        s.run("card --ask a");
        s.run("tick");
        assert_eq!(s.goal("a")["errand"]["kind"], "card", "{}", s.log());
        let shown = s.run("inbox");
        assert!(shown.contains("waits for a review by ben"), "{shown}");
    });
}

#[test]
fn a_daemon_that_dies_while_the_worker_writes_changes_nothing() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        s.behave("search", "working");
        s.run("card --ask search");
        s.set("PEFLEET_WAIT_HUMAN", "1");
        let mut daemon = s.daemon();
        s.wait_until("the errand is sent", || {
            s.goal("search")["errand"]["sent_at"].is_number()
        });
        daemon.signal(libc::SIGKILL);
        daemon.ends();
        write_as_the_request_says(s, &tip(s));
        s.finish("search");
        s.run("tick");
        assert_eq!(results(s, "search"), ["done"], "{}", s.log());
        assert_eq!(s.prompts("search"), 2, "the goal and the errand");
    });
}

#[test]
fn a_park_card_is_for_one_request_even_before_a_gate() {
    play_on_one_terminal(|s| {
        s.steps(&json!([{"name":"work","prompt":"I"},{"name":"look","type":"gate"}]));
        s.run("add search A --steps-file steps.json");
        s.behave("search", "working");
        s.run("tick");
        let goal = s.goal("search");
        let token = goal["token"].as_str().unwrap();
        let request = s.last_request("search");
        assert!(request.contains(&format!("--park {token}")), "{request}");
        write_card(s, TITLE);
        let command = format!("card --goal search --park {token} card.json");
        s.run(&command);
        assert!(!s.run("inbox").contains(TITLE));
        s.replies(
            "search",
            &format!("PEFLEET_NEED_HUMAN: {token} choose"),
            "idle 99",
        );
        s.run("tick");
        let shown = s.run("inbox");
        for what in [
            TITLE,
            "Written by the worker",
            "May this go onto main?",
            "Nobody has tried",
        ] {
            assert!(shown.contains(what), "{shown}");
        }
        s.run("continue search try");
        s.refused(&command);
        assert!(!s.run("inbox").contains(TITLE));
    });
}

#[test]
fn a_park_card_can_be_written_without_a_gate() {
    play_on_one_terminal(|s| {
        s.run("add search A");
        s.behave("search", "human");
        s.run("tick");
        write_as_the_request_says(s, "");
        s.run("tick");
        assert!(s.run("inbox").contains(TITLE));
    });
}

#[test]
fn a_failed_continuation_keeps_the_reply_for_the_operator() {
    crate::scene::play_with_fake_clock(|s| {
        s.run("add search A");
        s.behave("search", "human");
        s.run("tick");
        write_as_the_request_says(s, "");
        s.run("tick");
        answer_in_the_file(s);
        s.run("card --take --goal search");
        s.behave("search", "nodeliver");
        s.refused("continue search");
        assert_eq!(s.status("search"), "park");
        // Writing another question tidies old cards, even after a month.
        s.ahead(31 * 86400);
        write_card(s, "Another question");
        s.run("card other card.json");
        assert!(
            s.run("monitor status")
                .contains("Unresolved operator replies: 1")
        );
        let shown = s.run("inbox --here");
        assert!(
            shown.contains("Why?") && shown.contains("Operator: check"),
            "{shown}"
        );
        s.behave("search", "working");
        s.run("continue search");
        assert!(
            s.run("monitor status")
                .contains("Unresolved operator replies: 0")
        );
    });
}

#[test]
fn a_park_card_errand_does_not_complete_the_step() {
    play(|s| {
        s.run("add search A");
        s.behave("search", "human");
        s.run("tick");
        s.run("tick");
        let token = s.goal("search")["token"].clone();
        s.behave("search", "working");
        s.run("card --ask search");
        s.run("tick");
        let request = s.last_request("search");
        assert!(
            request.contains("> needs a human decision: please choose an approach"),
            "{request}"
        );
        let errand = s.goal("search");
        let writing = errand["token"].as_str().unwrap();
        assert!(request.contains(&format!("--park {writing}")));
        assert!(s.run("list").contains("its worker writes the card"));
        s.refused("continue search");
        s.refused("accept search");
        write_as_the_request_says(s, "");
        s.finish("search");
        s.run("tick");
        assert_eq!(results(s, "search"), ["done"], "{}", s.log());
        assert_eq!(s.goal("search")["token"], token);
        write_card(s, "Late");
        s.refused(&format!("card --goal search --park {writing} card.json"));
        s.refused("accept search");
        assert_eq!(s.status("search"), "park");
        assert!(s.run("inbox").contains(TITLE));
    });
}

#[test]
fn a_park_card_can_be_asked_of_a_new_worker_in_bulk() {
    play(|s| {
        s.repository();
        s.run("add search A");
        s.behave("search", "human");
        s.run("tick");
        s.run("tick");
        s.worker_exits("search");
        s.refused("card --ask search");
        s.set(NEW_WORKER, "1");
        s.behave("search", "working");
        s.run("card --ask --all");
        s.run("tick");
        assert_eq!(s.opened(), 2, "{}", s.log());
        write_as_the_request_says(s, &tip(s));
        s.finish("search");
        s.run("tick");
        assert_eq!(results(s, "search"), ["done"], "{}", s.log());
        assert_eq!(s.status("search"), "park");
        assert!(s.run("inbox").contains(TITLE));
        s.run("continue search try");
        assert!(
            s.last_request("search")
                .contains("This is a request from pefleet.\n\nA\n")
        );
    });
}

#[test]
fn asking_for_a_park_card_does_not_retry_a_failed_setup() {
    play_on_one_terminal(|s| {
        s.repository();
        s.set(NEW_WORKER, "1");
        s.set("PEFLEET_WORKTREE_SETUP", "exit 1");
        s.run("add search A");
        s.run("tick");
        assert_eq!(s.status("search"), "park");
        s.run("card --ask --all");
        s.run("tick");
        assert_eq!(s.log().matches("SETUP search: started").count(), 1);
        assert_eq!(s.status("search"), "park");
    });
}

#[test]
fn verification_groups_manual_steps_on_one_park_card() {
    play_on_one_terminal(|s| {
        s.repository();
        s.steps(&json!([{"name":"verify","prompt_file":"verify.md"}]));
        s.run("add search A --steps-file steps.json");
        s.behave("search", "working");
        s.run("tick");
        let request = s.last_request("search");
        let goal = s.goal("search");
        let token = goal["token"].as_str().unwrap();
        assert!(request.contains(&format!("--park {token}")), "{request}");
        for rule in [
            "Finish all preparation",
            "ask once",
            "numbered checklist in `decide`",
            "same window and session",
            "Never sign in",
            "cards or logs",
        ] {
            assert!(request.contains(rule), "missing {rule}");
        }

        let first = "1. Window A, edit.example.test: sign in as editor.";
        let second = "2. Window B, read.example.test: sign in as reader.";
        let card = json!({
            "title": "Can you sign in for both checks?",
            "about": "The test pages are ready.",
            "decide": format!("{first}\n{second}"),
            "recommend": "Use the two open windows.",
            "purpose":"Check the change","progress":"Built","obstacle":"Review pending","reason":"Checks passed","waits":"Release pending","unsure": "Search results still need checking.",
        });
        write(&s.dir().join("card.json"), &card.to_string());
        s.run(&format!(
            "card --goal search --park {token} --commit {} card.json",
            tip(s)
        ));
        s.replies(
            "search",
            &format!("PEFLEET_NEED_HUMAN: {token} sign in for both checks"),
            "idle 99",
        );
        s.run("tick");
        let shown = s.run("inbox");
        let (_, rest) = shown.split_once(first).expect("first sign-in");
        assert!(rest.contains(second), "{shown}");
        assert_eq!(s.status("search"), "park");
    });
}

mod login_page {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    fn start(s: &mut Scene) -> String {
        s.run("add search A");
        s.behave("search", "working");
        s.run("tick");
        write_card(s, TITLE);
        s.goal("search")["token"].as_str().unwrap().into()
    }

    fn park(s: &Scene, token: &str, reason: &str) {
        s.replies(
            "search",
            &format!("PEFLEET_NEED_HUMAN: {token} {reason}"),
            "idle 99",
        );
        s.run("tick");
    }

    fn listener() -> TcpListener {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        socket.set_nonblocking(true).unwrap();
        socket
    }

    fn answer(socket: &TcpListener, status: &str, run: impl FnOnce() -> String) -> String {
        during(socket, status, || {}, run)
    }

    fn during(
        socket: &TcpListener,
        status: &str,
        change: impl FnOnce() + Send,
        run: impl FnOnce() -> String,
    ) -> String {
        std::thread::scope(|scope| {
            let server = scope.spawn(|| {
                let end = Instant::now() + Duration::from_secs(5);
                let mut stream = loop {
                    if let Ok((stream, _)) = socket.accept() {
                        break stream;
                    }
                    assert!(Instant::now() < end, "no HEAD request");
                    std::thread::sleep(Duration::from_millis(5));
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut input = BufReader::new(&stream);
                let mut request = String::new();
                while !request.ends_with("\r\n\r\n") {
                    assert_ne!(input.read_line(&mut request).unwrap(), 0);
                }
                assert_eq!(
                    request,
                    format!(
                        "HEAD /login HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
                        socket.local_addr().unwrap()
                    )
                );
                assert!(input.buffer().is_empty());
                change();
                if !status.is_empty() {
                    write!(stream, "HTTP/1.1 {status}\r\n\r\n").unwrap();
                } else {
                    let mut end = String::new();
                    assert_eq!(input.read_line(&mut end).unwrap(), 0);
                }
            });
            let shown = run();
            server.join().unwrap();
            shown
        })
    }

    #[test]
    fn only_an_explicit_request_prepares_the_page_and_a_new_park_notifies() {
        play_on_one_terminal(|s| {
            let token = start(s);
            assert!(s.last_request("search").contains("--login-page"));
            let socket = listener();
            let card = |token: &str| {
                format!(
                    "card --goal search --park {token} --login-page http://{}/login card.json",
                    socket.local_addr().unwrap()
                )
            };
            answer(&socket, "200 OK", || s.run(&card(&token)));
            park(s, &token, "Check inbox");
            let trap = listener();
            let redirect = format!(
                "302 Found\r\nLocation: http://{}/",
                trap.local_addr().unwrap()
            );
            s.set(
                "HTTP_PROXY",
                &format!("http://{}", trap.local_addr().unwrap()),
            );
            let shown = answer(&socket, &redirect, || s.run("inbox"));
            assert!(trap.accept().is_err());
            assert!(shown.contains("Do not log in yet"), "{shown}");
            let reference = shown
                .split_once("--prepare-login ")
                .unwrap()
                .1
                .split_whitespace()
                .next()
                .unwrap();
            let prepare = format!("continue --prepare-login {reference} search");
            assert!(answer(&socket, "", || s.run("list")).contains("Do not log in yet"));
            assert_eq!(s.status("search"), "park");
            answer(&socket, "200 OK", || s.refused(&prepare));
            s.refused("continue --prepare-login wrong search");
            let stage = &s.stage;
            during(
                &socket,
                "503 Unavailable",
                || stage.agent("pf-search", "working 100"),
                || s.refused(&prepare),
            );
            assert_eq!(s.status("search"), "park");
            s.stage.agent("pf-search", "idle 101");
            answer(&socket, "503 Unavailable", || s.run(&prepare));
            assert!(
                s.last_request("search")
                    .contains("Prepare the local login page")
            );
            let next = s.goal("search")["token"].as_str().unwrap().to_owned();
            assert_ne!(next, token);
            answer(&socket, "200 OK", || s.run(&card(&next)));
            let notify = s.dir().join("notify");
            crate::common::script(&notify, "#!/bin/bash\necho \"$2\" >> \"$STUB/notify.log\"");
            s.set("PEFLEET_NOTIFY", notify.to_str().unwrap());
            park(s, &next, "Local page answered. Check inbox");
            assert_eq!(s.notices_about("Local page answered"), 1);
            s.refused(&prepare);
            let ready = answer(&socket, "200 OK", || s.run("inbox"));
            assert!(
                ready.contains("Page answered")
                    && ready.contains(&format!("http://{}/login", socket.local_addr().unwrap())),
                "{ready}"
            );
            drop(socket);
            assert!(s.run("list").contains("No answer"));
            let stale = s.run("inbox");
            assert!(stale.contains("Do not log in yet"));
            let reference = stale
                .split_once("--prepare-login ")
                .unwrap()
                .1
                .split_whitespace()
                .next()
                .unwrap();
            let retry = format!("continue --prepare-login {reference} search");
            let (path, original) = the_card(s);
            let mut broken = original.clone();
            broken["login_page_v1"] = "http://localhost:80".into();
            write(&path, &broken.to_string());
            assert!(s.run("inbox").contains("Could not check"));
            s.refused(&retry);
            write(&path, &original.to_string());
            answer_in_the_file(s);
            s.refused(&retry);
            assert!(!s.run("inbox").contains("--prepare-login"));
        });
    }

    #[test]
    fn refuses_unsafe_destinations_and_leaves_an_old_card_alone() {
        play_on_one_terminal(|s| {
            let token = start(s);
            let socket = listener();
            let addr = socket.local_addr().unwrap();
            let old = format!("http://{addr}/login");
            write_card(s, &old);
            let write = format!("card --goal search --park {token}");
            s.run(&format!("{write} card.json"));
            for url in [
                "http://localhost:80",
                "http://[::ffff:127.0.0.1]:80",
                "http://127.1:80",
                "http://127.0.0.1:0",
                "http://127.0.0.1:65536",
                &format!("http://user@{addr}"),
                &format!("{old}?secret"),
                &format!("{old}#x"),
                &format!("{old}/%0a"),
                &format!("https://{addr}"),
            ] {
                let why = s.refused(&format!("{write} --login-page {url} card.json"));
                assert!(
                    why.contains("literal loopback") && !why.contains("secret"),
                    "{why}"
                );
            }
            assert!(socket.accept().is_err());
            for status in [
                "500 Error",
                "200 OK\r\nbroken",
                &format!("200 OK\r\nLong: {}", "a".repeat(8200)),
            ] {
                answer(&socket, status, || {
                    s.refused(&format!("{write} --login-page {old} card.json"))
                });
            }
            park(s, &token, "Check inbox");
            let shown = s.run("inbox");
            assert!(
                shown.contains(&old) && !shown.contains("--prepare-login"),
                "{shown}"
            );
            s.run("list");
            assert!(socket.accept().is_err());
            s.run("continue search");
            let next = s.goal("search")["token"].as_str().unwrap().to_string();
            answer(&socket, "200 OK", || {
                s.run(&format!(
                    "card --goal search --park {next} --login-page {old} card.json"
                ))
            });
            park(s, &next, "Check inbox");
            drop(socket);
            let shown = s.run("inbox");
            let reference = shown
                .split_once("--prepare-login ")
                .unwrap()
                .1
                .split_whitespace()
                .next()
                .unwrap();
            s.worker_exits("search");
            s.run(&format!("continue --prepare-login {reference} search"));
            assert_eq!(s.status("search"), "pending");
            s.run("tick");
            assert!(
                s.last_request("search")
                    .contains("Prepare the local login page")
            );
        });
    }
}
