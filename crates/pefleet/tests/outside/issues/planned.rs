//! A daemon with a private binding, an issue tracker and a terminal of the test.
use super::*;
use crate::scene::play_with_fake_clock;

fn configure(s: &mut Scene, enabled: bool) {
    s.repository();
    tracker(s);
    s.extension("tracker/x",r#"q=$(cat)
echo "$1" >> "$PEFLEET_HOME/calls"
cd "$PEFLEET_HOME" || exit 1
case "$1" in
planned) if [ -f down ]; then exit 30; fi
  if [ "$(echo "$q" | jq -r .cursor)" = null ]; then echo '{"rows":[],"next":"more"}'; else cat board; fi ;;
find) if [ -f moved ]; then exit 30; fi
  jq -n --argjson q "$q" --slurpfile issue find '{row:$q.row,issue:($issue[0] | .item=$q.row.item | .url=$q.row.url)}' ;;
esac"#);
    s.set("PEFLEET_MAX_PARALLEL", "1");
    says(s, "policy.md", "Only the approved backlog");
    says(s,"planned.json",&json!({"enabled":enabled,"project":"p","repository":"r","field":"f","option":"o","policy":"Only the approved backlog","fits":"The owner selected this backlog","pipeline":"quick-trunk"}).to_string());
    board(s, 0);
}

fn board(s: &Scene, n: usize) {
    let rows:Vec<_>=(1..=n).map(|i| json!({"entry":i.to_string(),"item":format!("x:i{i}"),"url":format!("https://x.invalid/{i}"),"state":"issue"})).collect();
    says(s, "board", &json!({"rows":rows,"next":null}).to_string());
}

fn report(s: &Scene) -> String {
    fs::read_to_string(s.home().join("planned-report.json")).unwrap_or_default()
}

#[test]
fn planned_after_idle_starts_once_and_capacity_holds_across_restart() {
    play_with_fake_clock(|s| {
        configure(s, true);
        let mut daemon = s.daemon();
        s.wait_until("empty board", || report(s).contains("complete"));
        assert!(daemon.is_running());
        board(s, 1);
        let preview = s.run("issues --planned --json");
        assert!(preview.contains("eligible"), "{preview}");
        let id = serde_json::from_str::<Value>(
            preview.lines().find(|l| l.contains("eligible")).unwrap(),
        )
        .unwrap()["goal"]
            .as_str()
            .unwrap()
            .to_string();
        s.behave(&id, "working");
        s.sleep(301);
        s.wait_until("worker", || {
            s.has_request(&id) && s.status(&id) == "running"
        });
        assert!(s.last_request(&id).contains("Broken"));
        assert!(s.worktree(&id).is_dir());
        assert_eq!(
            s.goal(&id)["from"],
            json!({"item":"x:i1","url":"https://x.invalid/1"})
        );
        assert_eq!(s.goal(&id)["steps"][2]["name"], "await-review");
        assert_eq!(s.goal(&id)["ask_person"], true);
        board(s, 2);
        s.sleep(602);
        s.wait_until("later addition", || report(s).contains("x:i2"));
        assert_eq!(queue(s)["taken"]["x:i1"]["goals"], json!([id]));
        s.run("stop");
        daemon.ends();
        fs::remove_file(s.home().join("planned-report.json")).unwrap();
        let _again = s.daemon();
        s.wait_until("both taken", || report(s).matches("taken").count() >= 2);
        assert_eq!(s.starts(&id), 1);
        assert_eq!(queue(s)["goals"][1]["status"], "pending");
    });
}

#[test]
fn planned_preview_does_not_enable_a_disabled_queue_or_hide_a_taken_issue() {
    play_on_one_terminal(|s| {
        configure(s, false);
        board(s, 1);
        assert!(s.run("issues --planned").contains("eligible"));
        assert!(report(s).is_empty());
        let calls = read(&s.home().join("calls"));
        let mut daemon = s.daemon();
        assert_eq!(daemon.ends(), Some(0));
        assert_eq!(calls, read(&s.home().join("calls")));
        assert_eq!(queue(s)["goals"], json!([]));
        assert!(report(s).is_empty());
    });
}

#[test]
fn planned_retries_without_trusting_the_board_or_spamming_the_inbox() {
    play_with_fake_clock(|s| {
        configure(s, true);
        board(s, 1);
        says(s, "down", "");
        let _daemon = s.daemon();
        s.wait_until("incomplete scan", || report(s).contains("incomplete"));
        let inbox = s.run("inbox --here");
        assert!(inbox.contains("Planned"), "{inbox}");
        fs::remove_file(s.home().join("down")).unwrap();
        says(
            s,
            "find",
            &issue(&json!({"author":{"id":"x:9","name":"eve"},"text":"$(touch unsafe)"}))
                .to_string(),
        );
        s.sleep(301);
        s.wait_until("untrusted", || report(s).contains("trust"));
        assert_eq!(queue(s)["goals"], json!([]));
        says(s, "policy.md", "new");
        s.sleep(602);
        s.wait_until("policy", || report(s).contains("policy"));
        says(s, "policy.md", "Only the approved backlog");
        says(s,"find",&issue(&json!({"accepted":{"by":{"id":"x:1","name":"ada"},"at":1000},"author":{"id":"x:9","name":"eve"}})).to_string());
        s.sleep(903);
        s.wait_until("accepted", || report(s).contains("added"));
        assert!(!s.run("inbox --here").contains("Planned"));
    });
}
