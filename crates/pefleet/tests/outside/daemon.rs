//! `pefleet run`

use std::fs;
use std::thread::sleep;
use std::time::Duration;

use serde_json::json;

use crate::common::{promised, read, root, script};
use crate::scene::{Scene, play_on_one_terminal, play_outside_of_a_sandbox, play_with_fake_clock};
use crate::scene::{play, under_test};

#[test]
fn run_stays_while_a_goal_is_parked_until_it_is_stopped() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.run("add a A");
        s.behave("a", "human");
        let mut daemon = s.daemon();
        s.wait_until("run waits", || s.log().contains("RUN waiting"));
        assert_eq!(s.status("a"), "park");
        // Nothing tells that it will not end, so give it some rounds.
        sleep(Duration::from_secs(1));
        assert!(daemon.is_running());

        assert!(s.run("stop").contains("Stopped the daemon"));
        daemon.ends();
        assert!(!s.home().join("daemon.pid").exists());
        assert_eq!(s.status("a"), "park", "the queue stays as it is");
        assert!(s.run("stop").contains("No daemon is running"));
    });
}

/// A service manager goes by this when it decides whether to start `run` again.
#[test]
fn the_exit_code_of_run_tells_a_stop_from_a_signal() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.behave("a", "human");
        s.run("add a A");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        let begin = |s: &Scene| {
            let before = s.log().matches("RUN waiting").count();
            let daemon = s.daemon_with_usual_signals();
            s.wait_until("run waits", || {
                s.log().matches("RUN waiting").count() > before
            });
            daemon
        };
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            let mut daemon = begin(s);
            daemon.signal(signal);
            assert_eq!(daemon.ends(), Some(130), "signal {signal}");
        }
        let mut daemon = begin(s);
        s.run("stop");
        assert_eq!(daemon.ends(), Some(0), "stop");
        assert!(
            s.log()
                .contains("RUN stopped: told to end by `pefleet stop`")
        );

        let mut daemon = begin(s);
        fs::rename(s.home(), s.stage.dir.join("moved")).unwrap();
        assert_eq!(daemon.ends(), Some(1), "the home is gone");
        fs::rename(s.stage.dir.join("moved"), s.home()).unwrap();

        s.run("done a");
        assert_eq!(s.try_run("run"), Some(0), "nothing is left to do");
    });
}

#[test]
fn stop_with_a_goal_leaves_the_daemon_alone() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.run("add a A");
        s.behave("a", "human");
        let mut daemon = s.daemon();
        s.wait_until("run waits", || s.log().contains("RUN waiting"));

        let said = s.refused("stop a");
        assert!(said.contains("pefleet done a."), "{said}");
        assert!(said.contains("pefleet rm a."), "{said}");
        assert!(said.contains("pefleet clean a."), "{said}");
        assert!(said.ends_with("\nusage: stop\n"), "{said}");
        assert!(daemon.is_running());
        assert!(s.run("stop").contains("Stopped the daemon"));
        daemon.ends();
    });
}

/// The queue is written to a file beside it first. A directory in its place is like a full disk.
const FILLS: &str = r#"echo x >> "$PEFLEET_HOME/runs"
mkdir -p "$PEFLEET_HOME/queue.json.tmp.$(cat "$PEFLEET_HOME/daemon.pid")/full""#;

fn end_outage(s: &Scene) {
    let pid = fs::read_to_string(s.home().join("daemon.pid")).unwrap();
    let obstacle = format!("queue.json.tmp.{}", pid.trim());
    fs::remove_dir_all(s.home().join(obstacle)).unwrap();
}

#[test]
fn an_answer_is_not_lost_while_the_queue_cannot_be_written() {
    play_on_one_terminal(|s| {
        s.extension("fills", FILLS);
        s.steps(&json!([{"name": "one", "prompt": "ONE", "checks": ["fills"]}]));
        s.run("add a A --steps-file steps.json");
        let mut daemon = s.daemon();
        s.wait_until("a person hears of it", || s.notices() > 0);
        // It tries again every 0.2 seconds.
        sleep(Duration::from_secs(1));
        assert_eq!((s.status("a").as_str(), s.notices()), ("running", 1));

        end_outage(s);
        assert_eq!(daemon.ends(), Some(0));
        assert_eq!((s.status("a").as_str(), s.notices()), ("done", 1));
        let runs = fs::read_to_string(s.home().join("runs")).unwrap();
        assert_eq!(runs, "x\n", "the check ran once");
    });
}

#[test]
fn a_daemon_goes_on_by_itself_once_the_queue_can_be_read_again() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.behave("a", "working");
        let mut daemon = s.daemon();
        s.wait_until("it works", || s.status("a") == "running");
        let file = s.home().join("queue.json");
        let sound = read(&file);
        fs::write(&file, sound.replacen(',', "", 1)).unwrap();
        s.wait_until("a person hears of it", || s.notices() > 0);
        assert!(s.refused("list").contains("cannot read queue.json: "));
        let before = s.log();
        // There is a round every 0.2 seconds.
        sleep(Duration::from_secs(1));
        assert_eq!((s.log(), s.notices()), (before, 1));

        fs::write(&file, sound).unwrap();
        s.finish("a");
        assert_eq!(daemon.ends(), Some(0));
        assert_eq!((s.status("a").as_str(), s.notices()), ("done", 1));
    });
}

#[test]
fn a_daemon_goes_on_by_itself_once_a_value_is_repaired() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.behave("a", "working");
        let mut daemon = s.daemon();
        s.wait_until("it works", || s.status("a") == "running");
        s.edit("a", "timeout_min", json!("1h"));
        s.wait_until("a person hears of it", || s.notices() > 0);
        let before = s.log();
        // There is a round every 0.2 seconds.
        sleep(Duration::from_secs(1));
        assert_eq!((s.log(), s.notices()), (before, 1));
        assert!(daemon.is_running());

        s.edit("a", "timeout_min", json!(60));
        s.finish("a");
        assert_eq!(daemon.ends(), Some(0));
        assert_eq!((s.status("a").as_str(), s.notices()), ("done", 1));
    });
}

/// The answer of its check waits for the repair. Who does not want to repair the goal can still get rid of it.
#[test]
fn a_goal_that_is_damaged_during_a_check_can_be_removed() {
    play_on_one_terminal(|s| {
        let slow = r#"touch "$PEFLEET_HOME/started"
until [ -e "$PEFLEET_HOME/go" ]; do sleep 0.1; done"#;
        s.extension("slow", slow);
        s.steps(&json!([{"name": "one", "prompt": "ONE", "checks": ["slow"]}]));
        s.run("add a A --steps-file steps.json");
        let mut daemon = s.daemon();
        s.wait_until("the check runs", || s.home().join("started").exists());
        s.edit("a", "timeout_min", json!(true));
        fs::write(s.home().join("go"), "").unwrap();
        s.wait_until("a person hears of it", || s.notices() > 0);
        assert!(s.log().contains("cannot read queue.json: a: timeout_min"));
        assert_eq!(s.status("a"), "running");

        s.run("done a");
        s.wait_until("the check is over", || s.goal("a")["check_run"].is_null());
        s.run("rm a");
        assert_eq!(daemon.ends(), Some(0));
        assert_eq!(s.notices(), 1);
    });
}

/// A check that notes when it begins, and ends when the file `go` is there, or after about 30 seconds
const SLOW: &str = r#"echo "$$" > "$PEFLEET_HOME/pid"
echo x >> "$PEFLEET_HOME/runs"
for _ in $(seq 300); do [ -e "$PEFLEET_HOME/go" ] && exit 0; sleep 0.1; done
exit 1"#;

/// While the check of one goal runs, the daemon goes on with the others.
#[test]
fn a_slow_check_does_not_hold_up_another_goal() {
    play_on_one_terminal(|s| {
        s.extension("slow", SLOW);
        s.steps(&json!([{"name": "one", "prompt": "ONE", "checks": ["slow"]}]));
        s.run("add a A --steps-file steps.json");
        let mut daemon = s.daemon();
        s.wait_until("the check runs", || s.home().join("runs").exists());
        s.steps(&json!([{"name": "one", "prompt": "ONE"}, {"name": "look", "type": "gate"}]));
        s.run("add b B --steps-file steps.json");
        s.wait_until("b is at its gate", || s.status("b") == "gate");
        assert_eq!(s.goal("a")["check_run"]["phase"], "running");

        fs::write(s.home().join("go"), "").unwrap();
        s.wait_until("a is done", || s.status("a") == "done");
        s.run("approve b");
        assert_eq!(daemon.ends(), Some(0));
        assert_eq!(s.status("b"), "done");
        assert_eq!(read(&s.home().join("runs")), "x\n");
    });
}

/// A daemon that is told to end cuts its checks off, and the next one runs them again.
#[test]
fn a_check_begins_again_after_the_daemon_restarts() {
    play_on_one_terminal(|s| {
        s.extension("slow", SLOW);
        s.steps(&json!([{"name": "one", "prompt": "ONE", "checks": ["slow"]}]));
        s.run("add a A --steps-file steps.json");
        let mut daemon = s.daemon();
        s.wait_until("the check runs", || s.home().join("pid").exists());
        let pid: i32 = read(&s.home().join("pid")).trim().parse().unwrap();
        s.run("stop");
        assert_eq!(daemon.ends(), Some(0));
        // SAFETY: kill with 0 sends nothing.
        assert_ne!(unsafe { libc::kill(pid, 0) }, 0, "the check has ended");
        assert_eq!(s.goal("a")["check_run"]["phase"], "queued");
        assert!(!s.log().contains("is lost"), "{}", s.log());
        assert_eq!(
            fs::read_dir(s.home().join("check-runs")).unwrap().count(),
            0
        );

        fs::write(s.home().join("go"), "").unwrap();
        assert_eq!(s.daemon().ends(), Some(0));
        assert_eq!(s.status("a"), "done");
        assert_eq!(read(&s.home().join("runs")), "x\nx\n");
    });
}

/// Checks with the same exclusive name run one after the other, whichever goals they belong to.
#[test]
fn checks_with_the_same_exclusive_name_do_not_overlap() {
    let mut files = promised("steps", ".json").into_iter();
    let (_, text) = files
        .find(|(name, _)| name == "steps-exclusive.json")
        .unwrap();
    play_on_one_terminal(|s| {
        let after = r#"echo "begin $PEFLEET_GOAL_ID" >> "$PEFLEET_HOME/runs"
for _ in $(seq 300); do [ -e "$PEFLEET_HOME/go-$PEFLEET_GOAL_ID" ] && break; sleep 0.1; done
echo "end $PEFLEET_GOAL_ID" >> "$PEFLEET_HOME/runs""#;
        s.extension("after", after);
        s.extension("hint", "exit 0");
        s.extension("watcher", "exit 0");
        s.steps(&serde_json::from_str(&text).unwrap());
        s.run("add a A --steps-file steps.json");
        s.run("add b B --steps-file steps.json");
        let mut daemon = s.daemon();
        let runs = || read(&s.home().join("runs"));
        s.wait_until("a check runs", || !runs().is_empty());
        let first = runs().trim_start_matches("begin ").trim().to_string();
        let second = if first == "a" { "b" } else { "a" };
        s.wait_until("the other one is due", || {
            s.goal(second)["check_run"]["phase"] == "queued"
        });
        // Give the rounds the time to make a mistake.
        sleep(Duration::from_secs(1));
        assert_eq!(runs(), format!("begin {first}\n"));

        fs::write(s.home().join(format!("go-{first}")), "").unwrap();
        s.wait_until("the second one runs", || runs().lines().count() == 3);
        let order = format!("begin {first}\nend {first}\nbegin {second}\n");
        assert_eq!(runs(), order);
        fs::write(s.home().join(format!("go-{second}")), "").unwrap();
        s.wait_until("both are at the gate", || {
            s.status("a") == "gate" && s.status("b") == "gate"
        });
        s.run("stop");
        daemon.ends();
    });
}

/// A condition has agreed to the work as it was before the queue could not be written.
#[test]
fn a_gate_does_not_open_for_work_that_changed_while_the_answer_waited() {
    play_on_one_terminal(|s| {
        s.repository();
        s.extension("gate/fills", FILLS);
        s.steps(&json!([
            {"name": "one", "prompt": "ONE"},
            {"name": "look", "type": "gate", "approve_if": ["gate/fills"]},
            {"name": "two", "prompt": "TWO"},
        ]));
        s.run("add a A --steps-file steps.json");
        s.behave("a", "commit:one.txt");
        // The last question of the first look, which has the tip of the branch by then. Every later look finds the new
        // one, whenever that is.
        let later = format!(
            "(cd '{}' && git commit -q --allow-empty -m later)",
            s.worktree("a").display()
        );
        s.before_git("--untracked-files=normal", 1, &later);
        let mut daemon = s.daemon();
        s.wait_until("a person hears of it", || s.notices() > 0);
        end_outage(s);
        assert_eq!(daemon.ends(), Some(0));
        assert_eq!(s.status("a"), "gate", "a person has to decide");
        assert_eq!(
            s.goal("a")["conditions"]["why"],
            "its work has changed while the conditions were asked"
        );
    });
}

/// Let goals park while notifications go to this program, or to the terminal if it is empty. Expect one line in the log
/// for each of these reasons.
#[track_caller]
fn warns_that_nobody_hears(s: &mut Scene, goals: &[&str], program: &str, reasons: &[&str]) {
    s.set("PEFLEET_NOTIFY", program);
    for id in goals {
        s.run(&format!("add {id} A"));
        s.behave(id, "human");
    }
    assert_eq!(s.daemon().ends(), Some(0));
    for id in goals {
        assert_eq!(s.status(id), "park");
    }
    let log = s.log();
    let warnings = log.lines().filter_map(|line| line.split_once(" WARN "));
    let mut warnings: Vec<_> = warnings.map(|(_, text)| text.to_string()).collect();
    warnings.sort();
    let way_out = match program {
        "" => "PEFLEET_NOTIFY can name a program that reaches you",
        _ => "Repair the program in PEFLEET_NOTIFY, or name another one",
    };
    let expected: Vec<_> = reasons.iter().map(|why| format!(
        "a notification may not have reached you, and later ones may not either: {why}. {way_out}"
    )).collect();
    assert_eq!(warnings, expected);
}

#[test]
fn a_missing_program_for_notifications_is_in_the_log_once() {
    play_outside_of_a_sandbox(|s| {
        let why = "no-such-notifier is not in the PATH";
        warns_that_nobody_hears(s, &["a", "b"], "no-such-notifier", &[why]);
    });
}

#[test]
fn a_program_for_notifications_that_fails_is_in_the_log_once_for_each_reason() {
    play_on_one_terminal(|s| {
        let (path, calls) = (s.dir().join("fails"), s.dir().join("calls"));
        let text = format!(
            "#!/usr/bin/env bash\necho \"$1\" >> '{}'\ncase \"$1\" in *' c '*) exit 4 ;; esac\nexit 3",
            calls.display()
        );
        script(&path, &text);
        let path = path.to_str().unwrap();
        let reasons = [3, 4].map(|code| format!("{path} failed with exit code {code}"));
        let reasons = [&*reasons[0], &*reasons[1]];
        warns_that_nobody_hears(s, &["a", "b", "c"], path, &reasons);
        assert_eq!(read(&calls).lines().count(), 3);
    });
}

#[test]
fn a_program_for_notifications_that_hangs_is_in_the_log() {
    play_outside_of_a_sandbox(|s| {
        let path = s.dir().join("hangs");
        script(&path, "#!/usr/bin/env bash\nsleep 60");
        let path = path.to_str().unwrap();
        let why = format!("{path} took longer than 5s and was stopped");
        warns_that_nobody_hears(s, &["a"], path, &[&why]);
    });
}

#[test]
fn a_terminal_that_cannot_show_notifications_is_in_the_log_once() {
    play_outside_of_a_sandbox(|s| {
        let path = s.dir().join("herdr");
        let real = root().join("tests/fake-herdr");
        let text = format!(
            "#!/usr/bin/env bash\n[ \"$1\" != notification ] || exit 3\nexec '{}' \"$@\"",
            real.display()
        );
        script(&path, &text);
        let path = path.to_str().unwrap();
        s.set("PEFLEET_HERDR", path);
        let why = format!("{path} failed with exit code 3");
        warns_that_nobody_hears(s, &["a", "b"], "", &[&why]);
    });
}

/// The clocks jump as they do after sleep. What the daemon measures without them, such as the limit of a program,
/// stands still then, and a test cannot see that.
#[test]
fn the_time_that_the_machine_slept_counts_for_no_worker() {
    play_with_fake_clock(|s| {
        s.set("PEFLEET_MAX_PARALLEL", "3");
        s.set("PEFLEET_IDLE_GRACE_SECS", "120");
        s.run("add silent A");
        s.run("add idle A");
        s.run("add limited A --timeout-min 30");
        s.behave("silent", "working");
        s.behave("idle", "silent");
        s.behave("limited", "working");
        let _daemon = s.daemon();
        s.wait_until("all work", || {
            let mut all = ["silent", "idle", "limited"].iter();
            all.all(|id| s.status(id) == "running")
        });
        s.transcript("silent");
        s.wait_until("the rounds know of the silence", || {
            !s.goal("silent")["transcript"].is_null() && !s.goal("idle")["idle_since"].is_null()
        });

        // Two naps of 25 minutes. Either is too long for a silence, and both together for the goal with a limit.
        for nap in 1..=2 {
            s.sleep(nap * 25 * 60);
            let naps = || s.log().matches("the machine was asleep for 25m").count();
            s.wait_until("the daemon has noticed it", || naps() == nap as usize);
            // There is a round every 0.2 seconds.
            sleep(Duration::from_secs(1));
        }
        for id in ["silent", "idle", "limited"] {
            assert_eq!((s.status(id).as_str(), s.prompts(id)), ("running", 1));
        }
        let list = s.run("list");
        let row = list.lines().find(|row| row.starts_with("silent")).unwrap();
        let quiet = row.split_whitespace().nth(3).unwrap();
        assert!(quiet.ends_with('s') && !quiet.contains('m'), "{list}");
    });
}

/// The daemon looks at the clocks before each decision, and not only once in a round.
#[test]
fn sleep_during_a_check_is_known_when_its_answer_counts() {
    play_with_fake_clock(|s| {
        let wait =
            r#"touch "$PEFLEET_HOME/begun"; until [ -e "$PEFLEET_HOME/go" ]; do sleep 0.1; done"#;
        s.extension("slow", wait);
        s.steps(&json!([{"name": "one", "prompt": "ONE", "checks": ["slow"]}]));
        s.run("add a A --steps-file steps.json");
        let mut daemon = s.daemon();
        s.wait_until("the check runs", || s.home().join("begun").exists());
        s.sleep(25 * 60);
        fs::write(s.home().join("go"), "").unwrap();
        assert_eq!(daemon.ends(), Some(0));
        let log = s.log();
        let asleep = log.find("the machine was asleep").expect(&log);
        assert!(asleep < log.find("DONE a").unwrap(), "{log}");
    });
}

#[test]
fn a_daemon_that_is_stopped_right_after_sleep_tells_the_next_one() {
    play_with_fake_clock(|s| {
        // So that no round comes between the sleep and the end
        s.set("PEFLEET_TICK_SECS", "600");
        s.run("add a A");
        s.behave("a", "working");
        let mut daemon = s.daemon();
        s.wait_until("it works", || s.status("a") == "running");
        s.transcript("a");
        sleep(Duration::from_secs(1));
        s.sleep(25 * 60);
        s.run("stop");
        daemon.ends();
        s.run("tick");
        assert_eq!((s.status("a").as_str(), s.prompts("a")), ("running", 1));
    });
}

/// Where macOS does not protect its own programs, they do not start with the library of the fake clock. Here, they may
/// be protected, and then it does not reach them anyway. So the check is a program of our own. It looks at its clock and
/// not for the variable, because the library would have taken that away from it too.
#[test]
fn the_fake_clock_stays_in_pefleet() {
    play_with_fake_clock(|s| {
        s.sleep(25 * 60);
        let look = r#"
            #include <stdio.h>
            #include <time.h>
            int main(void) {
              struct timespec now;
              clock_gettime(CLOCK_REALTIME, &now);
              // The library does not replace `time`.
              if (now.tv_sec - time(NULL) < 60) return 0;
              puts("it has the fake clock");
              return 20;
            }"#;
        s.extension_in_c("look", look);
        s.steps(&json!([{"name": "one", "prompt": "ONE", "checks": ["look"]}]));
        s.run("add a A --steps-file steps.json");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.goal("a")["park_reason"]);
    });
}

/// How pefleet tells a person to call it for this queue
fn pefleet_here(s: &Scene) -> String {
    let (sandbox, home) = (s.stage.dir.display(), s.home());
    format!(
        "PEFLEET_SANDBOX={sandbox} PEFLEET_HOME={} pefleet",
        home.display()
    )
}

/// A goal with three steps: design, review (a gate), implementation
fn add_gated(s: &Scene, id: &str, more: &str) {
    s.steps(&json!([
        {"name": "design", "prompt": "write a design note"},
        {"name": "review", "type": "gate", "note": "check the design"},
        {"name": "impl", "prompt": "implement it"},
    ]));
    s.run(&format!(
        "add {id} 'build the search feature' --steps-file steps.json {more}"
    ));
}

#[test]
fn run_ends_when_nothing_can_go_on_by_itself() {
    play_on_one_terminal(|s| {
        s.run("add a A --resources x");
        s.run("add b B --resources x --after a");
        s.run("add c C");
        s.run("add d D --after c");
        s.behave("c", "human");
        add_gated(s, "e", "");
        s.run("add f F --after e");
        assert_eq!(s.try_run("run"), Some(0));
        let all = ["a", "b", "c", "d", "e", "f"].map(|id| s.status(id));
        let expected = ["done", "done", "park", "pending", "gate", "pending"];
        assert_eq!(
            all, expected,
            "a goal that waits does not release the goals after it"
        );
        assert!(!s.home().join("daemon.pid").exists());
    });
}

/// It stays while goals wait for a person, and the next round picks up what the person has decided.
#[test]
fn a_daemon_that_waits_picks_up_what_a_person_decides() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.set("PEFLEET_MAX_PARALLEL", "9");
        add_gated(s, "a", "");
        s.run("add b B --after a");
        add_gated(s, "r", "");
        add_gated(s, "v", "");
        s.run("add c C");
        s.behave("c", "human");
        let mut daemon = s.daemon();
        let at = |s: &Scene| ["a", "r", "v", "c"].map(|id| s.status(id));
        s.wait_until("all wait", || {
            at(s) == ["gate", "gate", "gate", "park"] && s.log().contains("RUN waiting")
        });
        // Nothing tells that it will not end, so give it some rounds.
        sleep(Duration::from_secs(1));
        assert!(daemon.is_running());
        assert_eq!(at(s), ["gate", "gate", "gate", "park"]);
        assert_eq!(
            s.status("b"),
            "pending",
            "a goal at a gate does not release the goals after it"
        );
        let log = s.log();
        let stop = format!("Stop with: {} stop", pefleet_here(s));
        assert!(log.contains(&stop), "{log}");
        assert_eq!(
            log.matches("RUN waiting").count(),
            1,
            "the start of the wait is logged once"
        );

        s.run("reject r 'go with plan B'");
        s.wait_until("r is back at its gate", || {
            s.prompts("r") == 2 && s.status("r") == "gate"
        });
        assert!(s.screen("r").contains("go with plan B"));
        s.behave("c", "done");
        s.run("continue c");
        s.wait_until("c is done", || s.status("c") == "done");
        s.verdict("v", "approve");
        s.wait_until("v is done", || s.status("v") == "done");
        s.run("approve r");
        s.wait_until("r is done", || s.status("r") == "done");
        assert!(daemon.is_running());

        s.run("approve a");
        assert_eq!(
            daemon.ends(),
            Some(0),
            "it ends by itself when everything is done"
        );
        assert_eq!([s.status("a"), s.status("b")], ["done", "done"]);
        assert!(!s.home().join("daemon.pid").exists());
    });
}

/// Somebody installs a new pefleet while the daemon runs. Its next rounds use what it has, and only the hooks of some
/// terminals call the new program, which every version answers.
#[test]
fn a_daemon_goes_on_when_its_program_is_replaced() {
    play(|s| {
        let installed = s.stage.dir.join("installed");
        // Another process copies it: on Linux, a file that is open for writing cannot be run.
        let mut cp = std::process::Command::new("cp");
        let copied = cp.arg(under_test()).arg(&installed).status().unwrap();
        assert!(copied.success());
        s.call_by(&installed);
        s.run("add a A");
        s.run("add b B --after a");
        s.behave("a", "working");
        let mut daemon = s.daemon();
        s.wait_until("a has its request", || {
            s.has_request("a") && hooks_have_told(s, "a")
        });

        let new = s.stage.dir.join("new");
        let text = format!(
            "#!/bin/sh\n[ \"$1\" != worker-event ] || exec '{}' \"$@\"\nexit 99",
            under_test().display()
        );
        script(&new, &text);
        fs::rename(new, &installed).unwrap();
        assert_eq!(s.try_run("list"), Some(99));
        s.finish("a");
        assert_eq!(daemon.ends(), Some(0));
        assert_eq!([s.status("a"), s.status("b")], ["done", "done"]);
    });
}

/// Under tmux and in Orca, the hooks of the worker have told of the request. Elsewhere there are none.
fn hooks_have_told(s: &Scene, id: &str) -> bool {
    let Ok(launches) = fs::read_dir(s.home().join("workers").join(id)) else {
        return true;
    };
    launches.flatten().all(|launch| {
        let events = launch.path().join("events.jsonl");
        !events.exists() || read(&events).contains("UserPromptSubmit")
    })
}

/// A goal that is done stays watched while its worker lives. While its terminal does not answer, nobody knows.
#[test]
fn run_stays_for_a_watched_done_goal_while_its_worker_lives() {
    play(|s| {
        s.set("PEFLEET_WATCH_SECS", "0");
        s.extension("ci", "echo live >> \"$STUB/watches\"");
        s.steps(&json!([
            {"name": "impl", "prompt": "IMPL"},
            {"name": "review", "type": "gate", "watch": ["ci"]},
        ]));
        s.run("add a A --steps-file steps.json");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate", "{}", s.log());
        s.run("approve a");
        s.set("PEFLEET_WAIT_HUMAN", "1");
        // Only the daemon runs through this wrapper. Count calls that began
        // after disconnect and have already returned, including Orca status
        // which reports the outage with a successful exit.
        let wrapper = s.stage.dir.join("probe");
        script(
            &wrapper,
            r#"#!/bin/bash
if [ ! -f "$STUB/unreachable" ]; then exec "$FAKE_TERMINAL" "$@"; fi
"$FAKE_TERMINAL" "$@"
code=$?
echo "$1" >> "$STUB/disconnected"
exit "$code"
"#,
        );
        let key = format!("PEFLEET_{}", s.terminal.to_uppercase());
        let fake = root().join(format!("tests/fake-{}", s.terminal));
        s.set("FAKE_TERMINAL", fake.to_str().unwrap());
        s.set(&key, wrapper.to_str().unwrap());
        let mut daemon = s.daemon();
        s.forget(&key);
        s.forget("FAKE_TERMINAL");
        s.wait_until("run waits", || s.log().contains("RUN waiting"));
        let watches = || s.stage.calls("watches").len();
        let before = watches();
        s.wait_until("another live round", || watches() > before);
        assert!(daemon.is_running());

        s.terminal_answers(false);
        // A probe past the stand-in's availability check can still see
        // the agent disappear. Let it finish while the agent is present.
        let probes = || s.stage.calls("disconnected").len();
        s.wait_until("daemon saw disconnect", || probes() > 0);
        s.worker_exits("a");
        let list = s.run("list");
        assert!(
            list.contains("not watched, because its terminal does not answer"),
            "{list}"
        );
        // Each round probes for the watcher and again to decide whether to stay.
        let before = probes();
        s.wait_until("another disconnected round", || probes() >= before + 3);
        assert!(daemon.is_running());

        s.terminal_answers(true);
        assert_eq!(daemon.ends(), Some(0));
    });
}

#[test]
fn a_daemon_notices_a_declaration_that_comes_after_its_goal_was_parked() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.run("add a A --timeout-min 0");
        s.behave("a", "working");
        let mut daemon = s.daemon();
        s.wait_until("a is parked", || s.status("a") == "park");
        s.finish("a");
        s.wait_until("the declaration is noticed", || {
            s.goal("a")["done_ready_at"].is_number()
        });
        assert_eq!(s.status("a"), "park");
        assert!(daemon.is_running());
        s.run("accept a");
        assert_eq!(
            daemon.ends(),
            Some(0),
            "it ends once everything is accepted and done"
        );
        assert_eq!(s.status("a"), "done");
    });
}

/// Somebody who has not said where the queue is works in a linked worktree, or below the main checkout. The queue is
/// in the main checkout, and so are relative paths in its settings.
#[test]
fn a_goal_and_its_daemon_find_the_queue_from_anywhere_in_the_repository() {
    play_outside_of_a_sandbox(|s| {
        s.repository();
        let dir = s.stage.dir.to_path_buf();
        fs::write(s.dir().join(".gitignore"), ".pefleet/\n").unwrap();
        s.git("add .gitignore");
        s.git("commit -qm ignore");
        let linked = dir.join("linked");
        s.git(&format!("worktree add -q -b linked {}", linked.display()));
        s.unset("PEFLEET_HOME");
        s.run("init");
        let home = s.dir().join(".pefleet");
        let (setup, check) = (dir.join("setup"), dir.join("check"));
        let conf = format!(
            "PEFLEET_LOG=a.log\nPEFLEET_WORKTREE_ROOT=../places\nPEFLEET_WORKTREE_SETUP='echo \"$PEFLEET_HOME\" > \"{}\"'\n",
            setup.display()
        );
        fs::write(home.join("pefleet.conf"), conf).unwrap();
        let mine = format!(
            "#!/bin/sh\necho \"$PEFLEET_HOME\" > '{}'\n",
            check.display()
        );
        fs::create_dir_all(home.join("extensions")).unwrap();
        script(&home.join("extensions/mine"), &mine);
        let below = linked.join("sub");
        let steps = json!([{"name": "one", "prompt": "x", "checks": ["mine"]}]);
        fs::write(below.join("steps.json"), steps.to_string()).unwrap();

        s.run_in(&below, "add a A --steps-file steps.json");
        s.behave("a", "commit:made.txt");
        s.run_in(&below, "tick");
        s.run_in(&s.dir().join("sub"), "tick");
        let queue: serde_json::Value =
            serde_json::from_str(&read(&home.join("queue.json"))).unwrap();
        let a = &queue["goals"][0];
        assert_eq!(a["status"], "done");
        let worktree = dir.join("places/a");
        assert_eq!(
            a["worktree"],
            json!(worktree),
            "a relative path starts at the main checkout"
        );
        let home_text = format!("{}\n", home.display());
        assert_eq!([read(&setup), read(&check)], [home_text.clone(), home_text]);
        let log = s.dir().join("a.log");
        assert!(!read(&log).is_empty());
        assert!(!below.join("a.log").exists() && !s.dir().join("sub/a.log").exists());

        // The daemon of this queue, stopped from the linked worktree
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.run("add b B");
        s.behave("b", "human");
        let mut daemon = s.daemon_in(&s.dir().join("sub"));
        s.wait_until("run waits", || read(&log).contains("RUN waiting"));
        assert!(
            read(&log).contains("Stop with: pefleet stop\n"),
            "{}",
            read(&log)
        );
        let pid = read(&home.join("daemon.pid"));
        let said = s.run_in(&linked, "stop");
        assert!(
            said.contains(&format!("Stopped the daemon (PID {})", pid.trim())),
            "{said}"
        );
        daemon.ends();
        assert!(!home.join("daemon.pid").exists());
        assert!(!read(&log).contains("crashed"), "{}", read(&log));
    });
}

/// A goal that is done and not merged yet, with a note
#[track_caller]
fn finished(s: &mut Scene, id: &str) {
    s.repository();
    // A round stops cleaning up after a tick. Here it has to get to the end also on a busy computer.
    s.set("PEFLEET_WATCH_SECS", "0");
    s.set("PEFLEET_TICK_SECS", "60");
    s.run(&format!("add {id} 'goal {id}'"));
    s.behave(id, &format!("commit:{id}.txt"));
    s.run("tick");
    s.run("tick");
    assert_eq!(s.status(id), "done", "{}", s.log());
    fs::create_dir_all(s.goal_dir(id)).unwrap();
    fs::write(s.goal_dir(id).join("design.md"), "a note\n").unwrap();
    s.forget("PEFLEET_TICK_SECS");
}

/// Nothing of the goal is left but its notes.
#[track_caller]
fn gone(s: &Scene, id: &str) {
    assert!(s.has_left(id), "{}", s.log());
    assert!(!s.worktree(id).exists());
    assert!(!s.has_branch(&format!("pefleet/{id}")));
    assert_eq!(read(&s.goal_dir(id).join("design.md")), "a note\n");
    s.run("check");
}

/// Each reason is told once.
#[test]
fn run_stays_until_the_work_is_merged_and_while_git_does_not_answer() {
    play_on_one_terminal(|s| {
        finished(s, "a");
        s.set("PEFLEET_WAIT_HUMAN", "1");
        let (git, aside) = (s.dir().join(".git"), s.stage.dir.join("aside"));
        fs::rename(&git, &aside).unwrap();
        let mut daemon = s.daemon();
        let pefleet = pefleet_here(s);
        let silent = format!(
            "cannot be cleaned up yet: a (git does not list the branches of {}). To take a goal out of the queue as it is: {pefleet} rm ID",
            s.dir().display()
        );
        s.wait_until("git is silent", || s.log().contains(&silent));
        // There is a round every 0.2 seconds.
        sleep(Duration::from_secs(1));
        assert_eq!(s.log().matches("cannot be cleaned up yet").count(), 1);

        fs::rename(&aside, &git).unwrap();
        let unmerged = format!(
            "not in their target branch yet: a. If they were squashed or rebased: {pefleet} clean a"
        );
        s.wait_until("the work is not merged", || s.log().contains(&unmerged));
        sleep(Duration::from_secs(1));
        assert_eq!(s.log().matches("not in their target").count(), 1);
        assert!(daemon.is_running());

        s.git("merge -q --no-ff -m merge pefleet/a");
        assert_eq!(daemon.ends(), Some(0));
        assert!(s.log().contains("RUN finished"));
        gone(s, "a");
    });
}

#[test]
fn run_does_not_stay_for_work_that_was_pushed() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.repository();
        s.steps(&json!([
            {"name": "impl", "prompt": "I"},
            {"name": "pr", "prompt": "P", "push": true},
        ]));
        s.run("add a A --steps-file steps.json");
        // The step that pushes needs no commit of its own, so the worker may try again in vain.
        s.behave("a", "commit:a.txt");
        assert_eq!(s.daemon().ends(), Some(0));
        assert_eq!(s.status("a"), "done");
        let told = format!(
            "TIDY not cleaned up, because pefleet does not see them in their target branch: a. If they are merged: {} clean a",
            pefleet_here(s)
        );
        assert!(s.log().contains(&told), "{}", s.log());
    });
}

#[test]
fn monitor_is_optional_and_finishing_clears_the_gap() {
    play_with_fake_clock(|s| {
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.run("add a A");
        s.behave("a", "human");
        assert!(s.run("monitor status").contains("off"));
        s.refused("monitor on extra");
        let mut daemon = s.daemon();
        s.wait_until("parked", || s.log().contains("RUN waiting"));
        s.ahead(300);
        let file = s.home().join("monitor.json");
        assert!(!file.exists());
        s.run("monitor on");
        s.wait_until("first absence", || read(&file).contains("missing"));
        let missing = read(&file);
        s.run("monitor on");
        assert_eq!(read(&file), missing);
        s.run("monitor off");
        s.ahead(600);
        s.run("monitor on");
        s.wait_until("new grace", || read(&file).contains("missing"));
        s.run("done a");
        assert_eq!(daemon.ends(), Some(0));
        assert!(read(&file).contains("ready"));
        s.ahead(900);
        assert_eq!(s.daemon().ends(), Some(0));
        assert_eq!(s.notices_about("queue wait"), 0);
        assert!(s.run("monitor status").contains("stopped"));
    });
}

#[test]
fn monitor_preserves_a_failed_attempt_and_rearms_after_idle() {
    play_with_fake_clock(|s| {
        s.set("PEFLEET_WAIT_HUMAN", "1");
        let (path, calls) = (s.dir().join("fails"), s.dir().join("calls"));
        script(
            &path,
            &format!("#!/bin/bash\necho \"$@\" >> '{}'\nexit 3", calls.display()),
        );
        s.set("PEFLEET_NOTIFY", path.to_str().unwrap());
        s.run("monitor on");
        for (count, id) in ["a", "b"].into_iter().enumerate() {
            s.run(&format!("add {id} A"));
            s.behave(id, "human");
            let mut daemon = s.daemon();
            s.wait_until("parked", || {
                s.status(id) == "park" && read(&s.home().join("monitor.json")).contains("missing")
            });
            s.ahead(200 * (count as u32 + 1));
            s.wait_until("attempt", || {
                read(&calls).matches("no queue wait").count() > count
            });
            if count == 0 {
                crate::inbox::write_card(s, "Secret title");
                s.run("card private card.json");
                crate::inbox::answer_in_the_file(s);
                s.wait_until("summary attempt", || {
                    read(&calls).contains("unread inbox replies")
                });
                let sent = read(&calls);
                let summary = sent
                    .lines()
                    .find(|line| line.contains("unread inbox replies"))
                    .unwrap();
                assert!(summary.contains("pefleet inbox --here"), "{summary}");
                for text in ["Why?", "Secret", "private", s.home().to_str().unwrap()] {
                    assert!(!summary.contains(text), "{summary}");
                }
                assert!(s.run("card --take private").contains("Why?"));
            }
            s.run(&format!("done {id}"));
            assert_eq!(daemon.ends(), Some(0));
            assert!(read(&s.home().join("monitor.json")).contains("ready"));
        }
        assert_eq!(read(&calls).matches("unread inbox replies").count(), 1);
        assert!(s.log().contains("failed with exit code 3"));
        assert_eq!(read(&calls).matches("no queue wait").count(), 2);
        assert!(read(&calls).contains("pefleet wait"));
        assert!(!read(&calls).contains("queue wait resumed"));
    });
}

#[test]
fn monitor_rejects_a_damaged_or_linked_record() {
    play_on_one_terminal(|s| {
        let file = s.home().join("monitor.json");
        let other = s.dir().join("other");
        fs::write(&other, r#"{"version":1,"phase":"ready"}"#).unwrap();
        std::os::unix::fs::symlink(&other, &file).unwrap();
        assert!(s.refused("monitor off").contains("monitor.json"));
        assert!(file.is_symlink());
        fs::remove_file(&file).unwrap();
        for bad in ["broken", r#"{"version":2,"phase":"off"}"#] {
            fs::write(&file, bad).unwrap();
            assert!(s.refused("monitor on").contains("monitor.json"));
            assert_eq!(read(&file), bad);
        }
    });
}
