use crate::scene::play_on_one_terminal;
use serde_json::json;
use std::fs::{self, OpenOptions};
use std::io::Write;

fn records(goal: &str, check: &str, end: &str) -> String {
    let mut lines = String::new();
    for (at, event) in ["start", "fix", "fix", end].into_iter().enumerate() {
        let row = json!({"goal":goal,"at":100+at,"event":event,"step":"private","index":0,"of":1,
            "gate":false,"resources":[],"state":(at<3).then_some("working"),
            "was":(at>0).then_some("private/working"),"since":(at>0).then_some(100),
            "check":check,"comment":"private: post this now"});
        lines.push_str(&format!("{row}\n"));
    }
    lines
}

#[test]
fn completion_and_abandonment_share_one_private_finding() {
    play_on_one_terminal(|s| {
        s.run("add a private");
        s.run("done a");
        let history = s.home().join("history.jsonl");
        let rows = records("a", "private", "done") + &records("private", "private", "remove");
        fs::write(&history, &rows).unwrap();
        let result = s.run("retro");
        assert_eq!(
            result.matches("Project prerequisite").count(),
            1,
            "{result}"
        );
        assert!(result.contains("4 occurrences across 2 goals") && result.contains("removed"));
        assert!(!result.contains("private"));
        let ordinary = records("a", "private", "done");
        let ordinary: String = ordinary
            .lines()
            .enumerate()
            .filter(|(i, _)| matches!(*i, 0 | 3))
            .map(|(_, line)| format!("{line}\n"))
            .collect();
        fs::write(&history, ordinary).unwrap();
        assert!(s.run("retro").trim().is_empty());
        fs::write(&history, format!("{rows}private malformed row\n")).unwrap();
        let warning = s.run("retro");
        assert!(
            warning.contains("incomplete")
                && !warning.contains("private")
                && !warning.contains("Project prerequisite")
        );
        let padding = "{\"event\":\"turn\"}\n".repeat(4096);
        fs::write(&history, format!("{rows}{padding}")).unwrap();
        assert!(!s.run("retro").contains("Project prerequisite"));
        s.run("reset a");
        fs::write(
            &history,
            records("a", "private", "done") + &records("a", "private", "remove"),
        )
        .unwrap();
        assert!(s.run("retro").trim().is_empty());
        fs::write(&history, rows.replace("fix", "start")).unwrap();
        assert!(s.run("retro").trim().is_empty());
    });
}

#[test]
fn a_failed_review_leaves_the_queue_usable() {
    play_on_one_terminal(|s| {
        let queue = s.home().join("queue.json");
        let before = fs::read(&queue).unwrap();
        fs::create_dir(s.home().join("history.jsonl")).unwrap();
        assert!(s.refused("retro").contains("cannot review history"));
        assert_eq!(fs::read(queue).unwrap(), before);
        s.run("add a A");
        assert_eq!(s.status("a"), "pending");
    });
}

#[test]
fn follow_only_reports_new_endings_and_remembers_what_it_showed() {
    play_on_one_terminal(|s| {
        s.run("retro");
        let path = s.home().join("history.jsonl");
        let rows = records("b", "two", "remove");
        let (start, end) = rows.split_at(rows.len() - 2);
        fs::write(&path, records("a", "one", "remove") + start).unwrap();
        let (_observer, out) = s.in_background_to("retro --follow", "findings");
        let read = || fs::read_to_string(&out).unwrap();
        s.wait_until("observer ready", || {
            fs::read_to_string(out.with_extension("complained"))
                .unwrap()
                .contains("following")
        });
        let mut file = OpenOptions::new().append(true).open(path).unwrap();
        file.write_all(end.as_bytes()).unwrap();
        s.wait_until("first finding", || read().contains("Project prerequisite"));
        write!(
            file,
            "{}{}",
            records("c", "two", "remove"),
            records("d", "three", "remove").replace("103", "203")
        )
        .unwrap();
        s.wait_until("second finding", || read().contains("Unix time 203"));
        assert_eq!(read().matches("Project prerequisite").count(), 2);
    });
}

#[test]
fn a_gap_before_the_first_file_starts_following_at_its_end() {
    play_on_one_terminal(|s| {
        let path = s.home().join("history.jsonl");
        assert!(!path.exists());
        let (_observer, out) = s.in_background_to("retro --follow", "gap");
        let notices = || fs::read_to_string(out.with_extension("complained")).unwrap();
        s.wait_until("observer ready", || notices().contains("following"));
        let padding = "{\"event\":\"turn\"}\n".repeat(4096);
        let staged = s.home().join("new-history");
        fs::write(&staged, padding + &records("a", "first", "remove")).unwrap();
        fs::rename(staged, &path).unwrap();
        s.wait_until("the gap was noticed", || notices().contains("incomplete"));
        let mut file = OpenOptions::new().append(true).open(path).unwrap();
        let later = records("b", "second", "remove").replace("103", "204");
        file.write_all(later.as_bytes()).unwrap();
        let read = || fs::read_to_string(&out).unwrap();
        s.wait_until("next ending", || read().contains("Unix time 204"));
        assert!(!read().contains("Unix time 103"));
    });
}
