//! Which queues the inbox shows and where an answer goes.

use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use serde_json::{Value, json};

use super::{goal_at_gate, inbox, say_yes, send, taken, waiting_daemon, write_card};
use crate::common::{read, write};
use crate::follow::{at_gate, says};
use crate::scene::{Scene, play_on_one_terminal, play_outside_of_a_sandbox};

#[test]
fn a_queue_has_the_name_of_its_project_in_every_view() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.edit("a", "status", Value::from("park"));
        s.edit("a", "parked_at", Value::from(5));
        s.edit("a", "park_reason", Value::from("which format counts?"));
        // Two projects, both with their queue in a directory of the same name
        let top = s.stage.dir.to_path_buf();
        for project in ["shop", "wiki"] {
            let home = top.join(project).join(".local/pefleet");
            fs::create_dir_all(&home).unwrap();
            for file in ["queue.json", ".sandbox"] {
                fs::copy(s.home().join(file), home.join(file)).unwrap();
            }
            s.set("PEFLEET_HOME", home.to_str().unwrap());
            // The daemon leaves the note by which the views find the queue, and ends.
            s.run("run");
        }

        let said = s.run("state --all");
        let names = said.lines().map(|line| {
            let object: Value = serde_json::from_str(line).unwrap();
            object["queue"]["name"].as_str().unwrap().to_string()
        });
        assert_eq!(names.collect::<Vec<_>>(), ["wiki", "shop"]);
        let shown = inbox(s);
        for name in ["\nwiki/a · ", "\nshop/a · "] {
            assert!(shown.contains(name), "no {name:?} in\n{shown}");
        }
        // A second queue in one of them, and a path that is not the shortest
        let home = top.join("shop/.pefleet");
        fs::create_dir_all(&home).unwrap();
        for file in ["queue.json", ".sandbox"] {
            fs::copy(s.home().join(file), home.join(file)).unwrap();
        }
        s.set("PEFLEET_HOME", home.to_str().unwrap());
        s.run("run");
        s.set("PEFLEET_HOME", "wiki/../shop/.local/pefleet");
        {
            let (view, second) = ("inbox", "shop/.local/a");
            let (mut pty, mut view) = s.view(view);
            let screen = pty.wait_until_it_shows("shop/a");
            for name in ["wiki/a", second] {
                assert!(screen.contains(name), "no {name:?} in\n{screen}");
            }
            assert!(!screen.contains("pefleet/a"), "{screen}");
            assert!(screen.contains("NEEDS YOU"), "{screen}");
            assert!(!screen.contains("THE OTHERS"), "{screen}");
            pty.keys.write_all(b"q").unwrap();
            assert_eq!(view.ends(), Some(0));
        }
    });
}

/// A second project also called home, with the same goals but its own queue.
fn peer(s: &Scene) -> PathBuf {
    let home = s.stage.dir.join("other/home");
    fs::create_dir_all(&home).unwrap();
    for file in ["queue.json", ".sandbox"] {
        fs::copy(s.home().join(file), home.join(file)).unwrap();
    }
    home
}

#[test]
fn inbox_recovery_keeps_same_named_queues_separate_without_showing_paths() {
    play_on_one_terminal(|s| {
        s.run("run");
        let other = peer(s);
        let first = s.home().join("monitor.json");
        write(&first, "broken");
        s.set("PEFLEET_HOME", other.to_str().unwrap());
        s.run("run");
        write(&other.join("monitor.json"), "broken");
        let warning = "Monitoring state unknown";
        let shown = inbox(s);
        let lines: Vec<_> = shown.lines().filter(|l| l.contains(warning)).collect();
        assert_eq!(lines.len(), 2, "{shown}");
        assert_ne!(lines[0], lines[1]);
        assert!(lines.iter().all(|l| !l.contains('/')));
        assert!(shown.starts_with("nothing needs you"));
        assert_eq!(s.run("inbox --here").matches(warning).count(), 1);
        let (mut narrow, _process) = s.narrow_inbox();
        narrow.wait_until_it_shows("pefleet inbox | cat");
    });
}

#[test]
fn inbox_here_reports_overrides_that_redirect_the_queue() {
    play_outside_of_a_sandbox(|s| {
        s.set("PEFLEET_QUEUE", "missing.json");
        let why = s.refused("inbox --here");
        assert!(
            why.contains("missing.json") && why.contains("unset PEFLEET_QUEUE"),
            "{why}"
        );
        s.unset("PEFLEET_QUEUE");
        write(&s.home().join("pefleet.conf"), "PEFLEET_HOME=obsolete\n");
        let why = s.refused("inbox --here");
        assert!(
            why.contains("obsolete/queue.json") && why.contains("pefleet.conf"),
            "{why}"
        );
    });
}

#[test]
fn inbox_here_explains_how_to_open_an_existing_queue() {
    play_outside_of_a_sandbox(|s| {
        s.repository();
        s.git("worktree add -b linked ../linked");
        let linked = s.stage.dir.join("linked");
        write_card(s, "Local question");
        s.run("card release card.json");
        let other = s.stage.dir.join("unrelated");
        s.set("PEFLEET_HOME", other.to_str().unwrap());
        s.run("init");
        s.run("run");
        write_card(s, "Private question");
        s.run("card release card.json");
        let marker = other.join("loaded");
        write(
            &other.join("pefleet.conf"),
            &format!("touch '{}'\n", marker.display()),
        );

        let config = s.dir().join(".git/config");
        let before = read(&config);
        s.set("PEFLEET_HOME", "");
        let why = s.refused("inbox --here");
        assert!(
            why.contains("no queue at") && why.contains(".pefleet/queue.json"),
            "{why}"
        );
        assert!(!why.contains("unrelated") && !why.contains("Private question"));
        let once = "PEFLEET_HOME='<queue-dir>' pefleet inbox --here";
        let local = "git config --local pefleet.home '<queue-dir>'";
        let advice = why.split_once("pefleet init").unwrap().0;
        assert!(advice.contains(once) && advice.contains(local), "{why}");
        assert_eq!(read(&config), before);

        let check = |s: &Scene| {
            for dir in [s.dir(), linked.clone()] {
                let shown = s.run_in(&dir, "inbox --here");
                assert!(shown.contains("Local question"), "{shown}");
                assert!(!shown.contains("Private question"), "{shown}");
            }
            assert!(!marker.exists());
        };
        let home = s.home();
        s.set("PEFLEET_HOME", home.to_str().unwrap());
        check(s);
        assert_eq!(read(&config), before);
        s.set("PEFLEET_HOME", "");
        s.git("config --local pefleet.home obsolete");
        let why = s.refused("inbox --here");
        assert!(
            why.contains("obsolete/queue.json") && why.contains(local),
            "{why}"
        );
        s.git(&format!("config --local pefleet.home '{}'", home.display()));
        let configured = read(&config);
        s.set("PEFLEET_HOME", "stale");
        let why = s.refused("inbox --here");
        assert!(
            why.contains("stale/queue.json") && why.contains("unset PEFLEET_HOME"),
            "{why}"
        );
        assert!(why.contains(once) && why.contains(local), "{why}");
        assert!(!s.dir().join("stale/queue.json").exists());
        s.unset("PEFLEET_HOME");
        check(s);
        assert_eq!(read(&config), configured);
        assert!(!s.dir().join(".pefleet/queue.json").exists());
        assert!(!linked.join(".pefleet/queue.json").exists());
        assert!(!s.dir().join("obsolete/queue.json").exists());
    });
}

#[test]
fn inbox_here_skips_discovery_and_cards_of_unavailable_queues() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.edit("a", "status", json!("park"));
        s.edit("a", "parked_at", json!(5));
        s.edit("a", "park_reason", json!("Which format?"));
        s.run("run");
        let other = peer(s);
        write_card(s, "First question");
        s.run("card release card.json");
        s.set("PEFLEET_HOME", other.to_str().unwrap());
        s.run("run");
        write_card(s, "Second question");
        s.run("card release card.json");
        let marker = other.join("loaded");
        write(
            &other.join("pefleet.conf"),
            &format!("touch '{}'\n", marker.display()),
        );

        s.set("PEFLEET_HOME", "missing");
        s.run("init");
        write_card(s, "Unavailable project");
        s.run("card prior card.json");
        fs::rename(s.dir().join("missing"), s.dir().join("moved")).unwrap();
        write_card(s, "Without a queue");
        s.run("card loose card.json");
        assert!(s.refused("inbox --here").contains("no queue at"));
        s.set("PEFLEET_HOME", "other/../home");
        let shown = s.run("inbox --here");
        assert!(
            shown.starts_with("SANDBOX ") && shown.contains("\ninbox --here\n2 need you"),
            "{shown}"
        );
        assert!(
            shown.contains("First question") && !shown.contains("Second question"),
            "{shown}"
        );
        assert!(!shown.contains("Without a queue"), "{shown}");
        assert!(!shown.contains("Unavailable project"), "{shown}");
        assert!(!marker.exists());
        let all = inbox(s);
        for title in [
            "First question",
            "Second question",
            "Without a queue",
            "Unavailable project",
        ] {
            assert!(all.contains(title), "{all}");
        }
        assert!(marker.exists());

        s.set("PEFLEET_HOME", other.to_str().unwrap());
        write(&other.join("queue.json"), "{");
        let shown = s.run("inbox --here");
        assert!(
            shown.contains("\n! ") && shown.contains("Second question"),
            "{shown}"
        );
        assert!(!shown.contains("First question"), "{shown}");
        s.set("PEFLEET_HOME", "../outside");
        assert!(s.refused("inbox --here").contains("PEFLEET_HOME"));
        s.unset("PEFLEET_HOME");
        s.run("init");
        assert!(
            s.run("inbox --here")
                .ends_with("inbox --here\nnothing needs you\n")
        );
        for bad in ["inbox --here --here", "inbox --all", "inbox --here extra"] {
            s.refused(bad);
        }
    });
}

#[test]
fn inbox_here_refreshes_and_answers_only_its_own_question() {
    play_on_one_terminal(|s| {
        at_gate(s);
        s.set("PEFLEET_FOLLOW", "follow/x");
        says(s, "others", "#12 waits for a review by bob", &[]);
        s.run("tick");
        let other = peer(s);
        s.run("monitor on");
        write(
            &s.home().join("monitor.json"),
            r#"{"version":1,"phase":"alerted","since":1}"#,
        );
        let (mut view, mut process) = s.view("inbox --here");
        let screen = view.wait_until_it_shows("hidden: 1 waits for others");
        assert!(
            screen.contains("Monitoring recovery unverified"),
            "{screen}"
        );
        assert!(screen.contains("pefleet monitor status"), "{screen}");
        s.run("monitor off");
        assert!(screen.contains("pefleet inbox --here"), "{screen}");
        send(&mut view, "h");
        view.wait_until_it_shows("WAIT FOR OTHERS");
        send(&mut view, "h");
        view.wait_until_it_shows("h shows 1 that");
        s.set("PEFLEET_HOME", other.to_str().unwrap());
        write_card(s, "Other question");
        assert!(s.run("card release card.json").contains("No inbox is open"));
        s.forget("PEFLEET_HOME");
        write_card(s, "Local question");
        assert!(!s.run("card release card.json").contains("No inbox is open"));
        let screen = view.wait_until_it_shows("Local question");
        assert!(!screen.contains("Monitoring recovery unverified"));
        assert!(
            screen.contains("1 needs you") && !screen.contains("Other question"),
            "{screen}"
        );
        say_yes(&mut view, "Answer yes to");
        view.wait_until_it_shows("Not read yet.");
        assert_eq!(taken(s)["answer"], "yes");
        s.run("card --close release --say 'Local report'");
        view.wait_until_it_shows("Local report");
        send(&mut view, "q");
        assert_eq!(process.ends(), Some(0));
        assert!(s.run("inbox --here").contains("Local report"));
        assert!(s.run("card another card.json").contains("No inbox is open"));
        s.set("PEFLEET_HOME", other.to_str().unwrap());
        assert!(
            s.refused("card --take release")
                .contains("nobody has answered")
        );
        let shown = s.run("inbox --here");
        assert!(
            shown.contains("Other question") && !shown.contains("Local report"),
            "{shown}"
        );
    });
}

#[test]
fn inbox_here_approves_only_the_selected_gate() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        let other = peer(s);
        let before = read(&other.join("queue.json"));
        let _daemon = waiting_daemon(s);
        let (mut view, _inbox) = s.view("inbox --here");
        say_yes(&mut view, "Next: again.");
        s.wait_until("the selected gate opens", || {
            s.step("search") == "3/3 again"
        });
        assert_eq!(read(&other.join("queue.json")), before);
        assert!(!other.join("verdicts").exists());
    });
}

#[test]
fn inbox_home_changes_during_refresh() {
    play_on_one_terminal(|s| {
        let other = peer(s);
        let link = s.dir().join("current");
        symlink(s.home(), &link).unwrap();
        s.set("PEFLEET_HOME", link.to_str().unwrap());
        let (mut view, _process) = s.view("inbox --here");
        view.wait_until_it_shows("nothing needs you");
        let next = s.dir().join("next");
        symlink(other, &next).unwrap();
        fs::rename(next, link).unwrap();
        view.wait_until_it_shows("The queue has changed");
    });
}

#[test]
fn an_inbox_reply_uses_the_inbox_notifier_even_for_another_queue() {
    play_on_one_terminal(|s| {
        s.run("run");
        let other = peer(s);
        s.set("PEFLEET_HOME", other.to_str().unwrap());
        s.run("run");
        s.run("monitor on");
        write_card(s, "Other question");
        s.run("card release card.json");
        let program = other.join("notify");
        let marker = other.join("called");
        crate::common::script(
            &program,
            &format!("#!/bin/bash\ntouch '{}'\n", marker.display()),
        );
        write(
            &other.join("pefleet.conf"),
            &format!("PEFLEET_NOTIFY='{}'\n", program.display()),
        );

        s.forget("PEFLEET_HOME");
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("Other question");
        say_yes(&mut view, "Answer yes to");
        view.wait_until_it_shows("Return to the original chat");
        view.wait_until_it_shows("Queue #");
        view.wait_until_it_shows("Not read yet.");
        assert!(!marker.exists());
        assert_eq!(s.notices_about("unread inbox reply"), 1);
    });
}
