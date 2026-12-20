use super::*;
use crate::common::script;
use crate::scene::play_with_fake_clock;
use std::os::unix::fs::PermissionsExt;

fn setup(s: &mut Scene, intake: bool, enabled: bool) {
    s.repository();
    let gh = s.home().join("fake-project");
    script(&gh, include_str!("project.py"));
    s.set("PEFLEET_GH", gh.to_str().unwrap());
    s.set("PEFLEET_TRACKER", "tracker/github");
    s.set("PEFLEET_TRACKER_PEOPLE", "github:1");
    s.set("PEFLEET_GITHUB_ISSUES", "ada/tools");
    says(s, "policy.md", "Only approved fixes");
    says(s,"planned.json",&json!({"enabled":intake,"project":"p","repository":"r","field":"f","option":"o","pipeline":"quick-trunk","policy":"Only approved fixes","fits":"Approved fixes"}).to_string());
    says(s,"project-sync.json",&json!({"version":1,"enabled":enabled,"writer":"github/project-status","host":"github.com","repo":"ada/tools","viewer":"u","selection":{"project":"p","repository":"r","field":"f","option":"o"},"building":"b","review":"v","done":"d"}).to_string());
    fs::set_permissions(
        s.home().join("project-sync.json"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    says(s, "option", "o");
}
fn add(s: &Scene, id: &str, more: &str) {
    s.run(&format!(
        "add {id} A --fits approved --from https://github.com/ada/tools/issues/1 {more}"
    ));
}
fn moves(s: &Scene) -> String {
    read(&s.home().join("moves"))
}
fn wait(s: &Scene, expected: &str) {
    s.wait_until(expected, || moves(s) == expected);
}

#[test]
fn project_sync_preview_and_disabled_daemon_never_write() {
    play_on_one_terminal(|s| {
        setup(s, false, false);
        add(s, "a", "");
        let text = s.run("issues --project-sync --json");
        assert!(
            text.contains("Building") && text.contains("github:i"),
            "{text}"
        );
        assert!(!s.home().join("project-sync-state.json").exists());
        says(s, "mode", "foreign");
        assert!(s.run("issues --project-sync").contains("foreign"));
        says(s, "mode", "duplicate");
        assert!(s.run("issues --project-sync").contains("ambiguous"));
        says(s, "mode", "");
        s.run("done a");
        assert!(s.run("issues --project-sync").contains("historical"));
        let before = read(&s.home().join("calls"));
        s.daemon().ends();
        assert_eq!(read(&s.home().join("calls")), before);
        assert!(moves(s).is_empty());
    });
}

#[test]
fn project_sync_review_rejection_approval_and_cleanup() {
    play_with_fake_clock(|s| {
        setup(s, false, true);
        s.steps(&json!([{"name":"work","prompt":"x"},{"name":"look","type":"gate"}]));
        add(s, "a", "--steps-file steps.json");
        s.behave("a", "working");
        let daemon = s.daemon();
        wait(s, "b");
        s.wait_until("running", || {
            s.status("a") == "running" && s.has_request("a")
        });
        s.git("-C ../repo.worktrees/a commit --allow-empty -qm a");
        s.finish("a");

        wait(s, "bv");
        s.behave("a", "working");
        s.run("reject a revise");
        wait(s, "bvb");
        s.wait_until("running", || {
            s.status("a") == "running" && s.has_request("a")
        });
        s.git("-C ../repo.worktrees/a commit --allow-empty -qm b");
        s.finish("a");
        wait(s, "bvbv");
        drop(daemon);
        add(s, "other", "--again");
        s.refused("approve a --whole-issue");
        assert!(
            s.run("issues --project-sync")
                .contains("owner action required")
        );
        s.run("rm other");
        let daemon = s.daemon();
        s.run("approve a --whole-issue");
        wait(s, "bvbvd");
        drop(daemon);
        s.git("merge -q pefleet/a");
        s.run("tick");
        s.run("tick");
        assert!(s.has_left("a"));
        assert!(s.run("issues --project-sync").contains("equal"));
        add(s, "b", "--again");
        assert!(s.run("issues --project-sync").contains("Building"));
        s.run("done b");
        assert!(s.run("issues --project-sync").contains("Review"));
    });
}

#[test]
fn project_sync_planned_recovers_without_replay_or_overwriting_manual_moves() {
    play_with_fake_clock(|s| {
        setup(s, true, true);
        s.extension("review/ran", "exit 0");
        s.behave("broken", "working");
        says(s, "mode", "lost");
        let daemon = s.daemon();
        wait(s, "b");
        s.wait_until("worker", || s.has_request("broken"));
        drop(daemon);
        says(s, "mode", "down");
        let daemon = s.daemon();
        s.wait_until("notice", || s.run("inbox --here").contains("project-sync"));
        says(s, "mode", "");
        s.sleep(301);
        s.wait_until("recovery", || {
            read(&s.home().join("project-sync-report.json")).contains("equal")
        });
        drop(daemon);
        says(s, "option", "o");
        let daemon = s.daemon();
        s.wait_until("override", || {
            read(&s.home().join("project-sync-report.json")).contains("manual")
        });
        assert_eq!(moves(s), "b");
        assert_eq!(queue(s)["goals"].as_array().unwrap().len(), 1);
        drop(daemon);
        // Return the exact row to the last verified value. Exercise the real
        // automatic pipeline and its landing checks in this disposable repo.
        says(s, "option", "b");
        let _daemon = s.daemon();
        s.git("-C ../repo.worktrees/broken commit --allow-empty -qm work");
        s.finish("broken");
        s.wait_until("suite", || {
            s.step("broken") == "2/4 suite" && s.status("broken") == "running"
        });
        write(&s.goal_dir("broken").join("suite.md"), "make test");
        let tested = s.tip("pefleet/broken");
        write(&s.goal_dir("broken").join("tested"), &tested);
        s.finish("broken");
        wait(s, "bv");
        s.run("approve broken --whole-issue");
        wait(s, "bvb");
        s.wait_until("land", || {
            s.step("broken") == "4/4 land" && s.status("broken") == "running"
        });
        s.finish("broken");
        wait(s, "bvbd");
        assert_eq!(s.tip("main"), tested);
        assert_eq!(queue(s)["taken"]["github:i"]["goals"], json!(["broken"]));
    });
}

#[test]
fn project_sync_rejects_a_changed_identity_on_a_later_field_page() {
    play_on_one_terminal(|s| {
        setup(s, false, true);
        add(s, "a", "");
        says(s, "mode", "swapped");
        s.refused("issues --project-sync");
        assert!(moves(s).is_empty());
    });
}
