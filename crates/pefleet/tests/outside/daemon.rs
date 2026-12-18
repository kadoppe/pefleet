//! `pefleet run`

use std::fs;
use std::thread::sleep;
use std::time::Duration;

use serde_json::json;

use crate::common::{promised, read, root, script};
use crate::scene::{Scene, play_on_one_terminal, play_outside_of_a_sandbox, play_with_fake_clock};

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
