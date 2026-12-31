use super::*;
use crate::common::script;
use crate::scene::play_with_fake_clock;
use std::os::unix::fs::{MetadataExt, PermissionsExt};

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

fn entry(s: &Scene) -> Value {
    s.run("issues --project-sync --json")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["item"] == "github:i")
        .unwrap()
}

#[test]
fn project_sync_distinguishes_plans_removal_and_missing_history() {
    play_on_one_terminal(|s| {
        setup(s, false, false);
        s.steps(&json!([{"name":"design","prompt":"x"},{"name":"look","type":"gate"}]));
        add(s, "design", "--steps-file steps.json");
        s.run("tick");
        s.run("tick");
        s.run("approve design");
        says(s, "option", "b");
        assert_eq!(entry(s)["inspection"]["kind"], "plan");
        s.run("clean design");
        s.run("tick");
        assert_eq!(entry(s)["inspection"]["parts"], json!({"design":"plan"}));
        add(s, "next", "--again --after-plan");
        assert!(entry(s)["inspection"].is_null());
        s.run("rm next");
        let row = entry(s);
        assert_eq!(row["inspection"]["kind"], "missing");
        assert_eq!(
            row["inspection"]["parts"],
            json!({"design":"plan","next":"removed"})
        );
        let mut old = queue(s);
        old["taken"]["github:i"]
            .as_object_mut()
            .unwrap()
            .remove("progress");
        says(s, "queue.json", &old.to_string());
        assert_eq!(entry(s)["inspection"]["parts"]["next"], "unknown");
        assert_eq!(entry(s)["inspection"]["parts"]["design"], "plan");
        says(s, "mode", "duplicate");
        assert!(entry(s)["inspection"].is_null());
    });
}

#[test]
fn project_sync_explains_a_cleaned_slice_without_requesting_more_work() {
    play_on_one_terminal(|s| {
        setup(s, false, true);
        s.steps(&json!([{"name":"work","prompt":"x"},{"name":"look","type":"gate"}]));
        add(s, "slice", "--steps-file steps.json");
        s.behave("slice", "commit:data");
        s.run("tick");
        let active = s.run("issues --project-sync");
        assert!(entry(s)["inspection"].is_null());
        assert!(
            active.contains("work in progress") && !active.contains("no active goal"),
            "{active}"
        );
        s.run("tick");
        let daemon = s.daemon();
        wait(s, "v");
        s.run("approve slice");
        wait(s, "vb");
        drop(daemon);
        s.git("merge -q pefleet/slice");
        s.run("tick");
        s.run("tick");
        assert!(s.has_left("slice"));
        let progress = &queue(s)["taken"]["github:i"]["progress"];
        assert_eq!(progress["removed"]["slice"], "unconfirmed");
        assert!(progress["whole"].is_null());
        let preview = s.run("issues --project-sync");
        assert!(
            preview.contains("slice (no longer in the queue)")
                && preview.contains("Building  whole issue completion unconfirmed")
                && preview.contains("no active goal")
                && preview.contains("inspect"),
            "{preview}"
        );
        assert!(!s.run("inbox --here").contains("slice"));
        let row = entry(s);
        assert_eq!(row["inspection"]["kind"], "unconfirmed");
        assert!(
            row["inspection"]["next"]
                .as_str()
                .unwrap()
                .contains("child")
        );
        let report = s.home().join("project-sync-report.json");
        for _ in 0..2 {
            let previous = fs::File::open(&report).ok();
            let inode = previous.as_ref().map(|file| file.metadata().unwrap().ino());
            let _daemon = s.daemon();
            s.wait_until("fresh idle Building report", || {
                fs::metadata(&report).is_ok_and(|m| Some(m.ino()) != inode)
                    && read(&report).contains("unconfirmed")
            });
            let saved: Value = serde_json::from_str(&read(&report)).unwrap();
            assert_eq!(saved["inspections"]["github:i"], row["url"]);
            let inbox = s.run("inbox --here");
            assert!(
                inbox.contains("1 idle Building") && inbox.contains("issues --project-sync"),
                "{inbox}"
            );
            assert!(!inbox.contains("Check project-sync"));
            let (mut view, _inbox) = s.view("inbox --here");
            view.wait_until_it_shows("1 idle Building");
        }
        says(s, "option", "d");
        assert!(entry(s)["inspection"].is_null());
        {
            let _daemon = s.daemon();
            s.wait_until("manual move", || read(&report).contains("manual move"));
            assert!(!s.run("inbox --here").contains("idle Building"));
        }
        assert_eq!(moves(s), "vb");
        says(s, "option", "b");
        s.run("rm slice");
        s.worker_exits("slice");
        add(s, "slice", "--again --steps-file steps.json");
        let again = entry(s);
        assert_eq!(again["work"]["generation"], 2);
        assert!(again["inspection"].is_null());
        assert!(again["work"]["evidence"]["removed"]["slice"].is_null());
        s.behave("slice", "working");
        s.run("tick");
        s.finish("slice");
        s.run("tick");
        s.run("approve slice");
        let reused = entry(s);
        assert_eq!(reused["inspection"]["parts"]["slice"], "plan");
        assert_eq!(reused["inspection"]["kind"], "missing");
    });
}

#[test]
fn project_sync_worker_explains_scope_on_first_and_replacement_cards() {
    play_on_one_terminal(|s| {
        setup(s, false, false);
        s.steps(&json!([{"name":"work","prompt":"x"},{"name":"look","type":"gate"}]));
        add(s, "fix", "--steps-file steps.json");
        s.behave("fix", "commit:fix");
        s.run("tick");
        let first = s.last_request("fix");
        assert!(
            first.contains("unverified requirements") && first.contains("--whole-issue"),
            "{first}"
        );
        s.run("tick");
        s.run("card --ask fix");
        s.run("tick");
        let replacement = s.last_request("fix");
        assert!(
            replacement.contains("This is an errand")
                && replacement.contains("unverified requirements"),
            "{replacement}"
        );
    });
}

#[test]
fn project_sync_offers_whole_issue_review_only_at_an_eligible_gate() {
    play_on_one_terminal(|s| {
        setup(s, false, false);
        s.steps(&json!([{"name":"work","prompt":"x"},{"name":"early","type":"gate"},{"name":"look","type":"gate"}]));
        add(s, "fix", "--steps-file steps.json");
        s.behave("fix", "commit:fix");
        s.run("tick");
        assert!(!s.last_request("fix").contains("unverified requirements"));
        s.run("tick");
        assert!(!s.run("inbox --here").contains("--whole-issue"));
        s.run("approve fix");
        s.run("tick");
        add(s, "other", "--again");
        assert!(!s.run("inbox --here").contains("--whole-issue"));
        s.run("rm other");
        crate::inbox::write_card(s, "Review the fix");
        let tip = s.tip("pefleet/fix");
        s.run(&format!(
            "card --goal fix --commit {} card.json",
            tip.trim()
        ));
        let inbox = s.run("inbox --here");
        assert!(
            inbox.contains("remaining") && inbox.find("ISSUE SCOPE") < inbox.find("WHY NOW"),
            "{inbox}"
        );
        assert!(
            inbox.contains("approve fix --whole-issue")
                && inbox.contains("https://github.com/ada/tools/issues/1")
                && inbox.contains("Building")
                && inbox.contains("Done"),
            "{inbox}"
        );
        crate::inbox::answer_in_the_file(s);
        let answered = s.run("inbox --here");
        assert!(
            answered.contains("Why?") && !answered.contains("--whole-issue"),
            "{answered}"
        );
    });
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
        assert!(entry(s)["inspection"].is_null());
        add(s, "b", "--again");
        assert!(entry(s)["inspection"].is_null());
        assert!(
            s.run("issues --project-sync")
                .contains("Done (d) -> Building (b)")
        );
        s.run("done b");
        assert!(
            s.run("issues --project-sync")
                .contains("Done (d) -> Building (b)")
        );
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

#[test]
fn project_sync_a_failed_recheck_never_claims_a_manual_move() {
    play_on_one_terminal(|s| {
        setup(s, false, true);
        add(s, "a", "");
        s.behave("a", "working");
        says(s, "mode", "no_inspect");
        let daemon = s.daemon();
        s.wait_until("failed recheck", || {
            read(&s.home().join("project-sync-report.json")).contains("blocked")
        });
        drop(daemon);
        assert!(moves(s).is_empty());
        says(s, "mode", "");
        says(s, "option", "b");
        s.run("done a");
        assert!(s.run("issues --project-sync").contains("manual move"));
    });
}

#[test]
fn project_sync_a_review_can_confirm_work_admitted_before_the_upgrade() {
    play_on_one_terminal(|s| {
        setup(s, false, true);
        s.steps(&json!([{"name":"work","prompt":"x"},{"name":"look","type":"gate"}]));
        add(s, "a", "--steps-file steps.json");
        let mut old = queue(s);
        old["taken"]["github:i"]
            .as_object_mut()
            .unwrap()
            .remove("progress");
        says(s, "queue.json", &old.to_string());
        s.behave("a", "commit:a.txt");
        s.run("tick");
        s.run("tick");
        let daemon = s.daemon();
        wait(s, "v");
        s.run("approve a --whole-issue");
        wait(s, "vd");
        drop(daemon);
    });
}

#[test]
fn project_sync_stale_approval_cannot_confirm_a_shortened_pipeline() {
    play_on_one_terminal(|s| {
        setup(s, false, true);
        let pipeline = s.home().join("pipelines/mine.json");
        fs::create_dir_all(pipeline.parent().unwrap()).unwrap();
        let mut steps = json!([{"name":"work","prompt":"x"},{"name":"look","type":"gate"},{"name":"land","prompt":"land"}]);
        write(&pipeline, &steps.to_string());
        add(s, "a", "--pipeline mine");
        s.behave("a", "commit:change");
        s.run("tick");
        s.run("tick");
        steps.as_array_mut().unwrap().pop();
        write(&pipeline, &steps.to_string());
        s.before_git(
            "refs/heads/pefleet/a",
            1,
            r#""$PEFLEET" change a --pipeline mine >/dev/null"#,
        );
        s.refused("approve a --whole-issue");
        assert_eq!(s.step("a"), "2/2 look");
        assert_eq!(s.status("a"), "gate");
    });
}

#[test]
fn project_sync_stale_receipt_cannot_claim_a_move_to_planned() {
    play_on_one_terminal(|s| {
        setup(s, false, true);
        add(s, "a", "");
        s.behave("a", "working");
        let daemon = s.daemon();
        wait(s, "b");
        drop(daemon);
        let path = s.home().join("project-sync-state.json");
        let mut state: Value = serde_json::from_str(&read(&path)).unwrap();
        state["pins"]["github:i"]["expected"] = json!("b");
        state["pins"]["github:i"]["pending"] = json!(["o", 1]);
        write(&path, &state.to_string());
        says(s, "option", "o");
        assert!(
            s.refused("issues --project-sync")
                .contains("project-sync-state.json")
        );
    });
}

#[test]
fn project_sync_discards_a_proposal_when_the_worker_parks_during_inspection() {
    play_on_one_terminal(|s| {
        setup(s, false, true);
        add(s, "a", "");
        s.behave("a", "working");
        assert!(
            s.run("issues --project-sync")
                .contains("Planned (o) -> Building (b)")
        );
        says(s, "mode", "pause");
        let _daemon = s.daemon();
        s.wait_until("inspection", || {
            s.home().join("inspecting").exists() && s.has_request("a")
        });
        s.worker_exits("a");
        s.wait_until("parked worker", || s.status("a") == "park");
        says(s, "mode", "");
        wait(s, "v");
        assert_eq!(moves(s), "v");
    });
}

#[test]
fn project_sync_partial_parent_and_independent_child() {
    play_with_fake_clock(|s| {
        setup(s, false, true);
        s.steps(&json!([{"name":"work","prompt":"x"},{"name":"look","type":"gate"}]));
        let review = |id: &str, start: &str, gate: &str| {
            s.behave(id, "working");
            let daemon = s.daemon();
            wait(s, start);
            s.wait_until("worker", || s.status(id) == "running" && s.has_request(id));
            s.git(&format!(
                "-C ../repo.worktrees/{id} commit --allow-empty -qm {id}"
            ));
            s.finish(id);
            wait(s, gate);
            daemon
        };
        add(s, "slice", "--steps-file steps.json");
        let daemon = review("slice", "b", "bv");
        s.run("approve slice");
        wait(s, "bvb");
        drop(daemon);
        s.git("merge -q pefleet/slice");
        s.run("tick");
        s.run("tick");
        assert!(s.has_left("slice"));
        says(s, "child-option", "o");
        says(s, "mode", "family");
        s.run("add child A --fits approved --from https://github.com/ada/tools/issues/2 --steps-file steps.json");
        let daemon = review("child", "bvbB", "bvbBV");
        s.run("approve child --whole-issue");
        wait(s, "bvbBVD");
        drop(daemon);
        assert_eq!(read(&s.home().join("option")), "b");
        assert_eq!(read(&s.home().join("child-option")), "d");
        assert_eq!(
            entry(s)["inspection"]["parts"],
            json!({"slice":"unconfirmed"})
        );
        s.git("merge -q pefleet/child");
        // A separately authorized final integration on the parent.
        add(s, "integration", "--again --steps-file steps.json");
        let daemon = review("integration", "bvbBVD", "bvbBVDv");
        // Wait for read-back before the operator edits the row.
        s.wait_until("parent review receipt", || {
            let state: Value =
                serde_json::from_str(&read(&s.home().join("project-sync-state.json"))).unwrap();
            state["pins"]["github:i"]["expected"] == "v"
        });
        drop(daemon);
        says(s, "option", "o");
        s.run("approve integration --whole-issue");
        let daemon = s.daemon();
        s.wait_until("manual override", || {
            read(&s.home().join("project-sync-report.json")).contains("manual move")
        });
        drop(daemon);
        assert_eq!(moves(s), "bvbBVDv");
        says(s, "option", "v");
        let _daemon = s.daemon();
        wait(s, "bvbBVDvd");
    });
}

const PREVIEW: &str = "issues --project-done --landed-only";
const CLOSE: &str = "issues --project-done --landed-only --approve-close github:i";

fn reviewed(s: &mut Scene) {
    setup(s, false, false);
    s.set("GH_TOKEN", "stand-in");
    s.steps(&json!([{"name":"work","prompt":"x"},{"name":"look","type":"gate"}]));
    add(s, "fix", "--steps-file steps.json");
    s.behave("fix", "commit:fix");
    s.run("tick");
    s.run("tick");
    s.run("approve fix --whole-issue");
    s.run("tick");
    says(s, "option", "d");
    says(s, "trunk", s.tip("pefleet/fix").trim());
}

fn authorize(s: &Scene, command: &str) {
    let preview = s.run(command);
    let row: Value = serde_json::from_str(preview.lines().nth(1).unwrap()).unwrap();
    assert_eq!(row["status"], "ready", "{preview}");
    says(s, "project-close.json", &row.to_string());
    fs::set_permissions(
        s.home().join("project-close.json"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
}

#[test]
fn project_done_previews_gaps_and_reports_incomplete_reads() {
    play_on_one_terminal(|s| {
        setup(s, false, false);
        says(s, "option", "d");
        says(s, "mode", "child");
        let preview = s.run(PREVIEW);
        assert!(
            preview.contains("no linked goal") && preview.contains("issues/2"),
            "{preview}"
        );
        assert!(!s.run("inbox --here").contains("project-done"));
        s.run("issues --project-done --notify");
        assert!(s.run("inbox --here").contains("project-done"));
        says(s, "mode", "truncated");
        assert!(s.refused(PREVIEW).contains("incomplete"));
        assert!(!read(&s.home().join("calls")).contains("mutation"));
    });
}

#[test]
fn project_done_requires_fresh_scope_landing_and_separate_authority() {
    play_on_one_terminal(|s| {
        reviewed(s);
        assert!(s.run("issues --project-done").contains("release required"));
        assert!(
            s.run("issues --project-done --release v1.0.0")
                .contains("unverified release")
        );
        s.refused(CLOSE);
        authorize(s, PREVIEW);
        says(s, "mode", "replace");
        assert!(s.refused(CLOSE).contains("final check failed"));
        assert!(s.home().join("replaced").exists());
        for mode in [
            "late-edit",
            "child",
            "edited",
            "reopened",
            "duplicate",
            "foreign",
            "revoked",
        ] {
            says(s, "mode", mode);
            s.refused(CLOSE);
        }
        says(s, "mode", "");
        says(s, "option", "b");
        s.refused(CLOSE);
        says(s, "option", "d");
        says(s, "trunk", &"1".repeat(40));
        s.refused(CLOSE);
        says(s, "trunk", s.tip("pefleet/fix").trim());
        add(s, "more", "--again");
        s.refused(CLOSE);
        assert!(!read(&s.home().join("calls")).contains("mutation"));
    });
}

#[test]
fn project_done_reconciles_a_lost_close_and_respects_reopening() {
    play_on_one_terminal(|s| {
        reviewed(s);
        authorize(s, PREVIEW);
        says(s, "mode", "lost");
        assert!(s.refused(CLOSE).contains("close uncertain"));
        let inbox = s.run("inbox --here");
        assert!(
            inbox.contains("github:i") && inbox.contains("close uncertain"),
            "{inbox}"
        );
        assert!(s.run(CLOSE).contains("already closed"));
        says(s, "mode", "reopened");
        s.refused(CLOSE);
        assert!(s.run(PREVIEW).contains("reopened"));
        assert_eq!(read(&s.home().join("calls")).matches("mutation").count(), 1);
    });
    play_on_one_terminal(|s| {
        reviewed(s);
        s.git("merge -q pefleet/fix");
        let notes = format!(
            "- Fixed. <!-- pefleet-receipt-v1 issue=1 commits={} state=complete -->",
            s.tip("main").trim()
        );
        write(
            &s.dir().join("CHANGELOG.md"),
            &format!("## 1.0.0\n\n{notes}\n"),
        );
        s.git("add CHANGELOG.md");
        s.git("commit -qm Release");
        says(s, "trunk", s.tip("main").trim());
        says(s, "notes", &notes);
        says(s, "mode", "fields");
        let preview = "issues --project-done --release v1.0.0";
        authorize(s, preview);
        s.refused(CLOSE);
        let command = format!("{preview} --approve-close github:i");
        assert!(s.run(&command).contains("\"status\":\"closed\""));
        assert_eq!(read(&s.home().join("calls")).matches("mutation").count(), 1);
    });
}

#[test]
fn user_outcome_examples_keep_missing_receipts_visible_after_landing() {
    // Exercise the contributor examples as scripted worker reports. Only the
    // owner chooses the scope. The command does not interpret the prose.
    let guide = read(&crate::common::root().join("CONTRIBUTING.md"));
    for (case, evidence) in [
        ("No host check", "stand-in passed"),
        ("Readiness lost", "no matching receipt"),
    ] {
        let report = guide
            .lines()
            .find(|line| line.starts_with(&format!("- **{case}.**")))
            .expect("missing worked example");
        assert!(
            report.contains(evidence) && report.contains("pending"),
            "{report}"
        );
        play_on_one_terminal(|s| {
            setup(s, false, false);
            s.steps(
                &json!([{"name":"impl","prompt_file":"impl.md"},{"name":"review","type":"gate"}]),
            );
            add(s, "fix", "--steps-file steps.json");
            s.behave("fix", "commit:fix");
            s.run("tick");
            assert!(s.last_request("fix").contains("observable result"));
            let notes = s.goal_dir("fix").join("notes.md");
            write(&notes, report);
            s.run("tick");
            let card = json!({
                "title":"Land this change only?", "about":report, "progress":"Implemented",
                "purpose":"Keep collecting in the original conversation",
                "decide":"Approve this slice only.", "recommend":"Yes, for this slice.",
                "obstacle":"Missing receipt", "reason":"Local checks passed",
                "waits":"Host access", "unsure":"The operator must check the next delivery."
            });
            write(&s.dir().join("card.json"), &card.to_string());
            s.run(&format!(
                "card --goal fix --commit {} card.json",
                s.tip("pefleet/fix").trim()
            ));
            let inbox = s.run("inbox --here");
            assert!(
                inbox.contains(evidence) && inbox.contains("pending"),
                "{inbox}"
            );
            s.run("approve fix");
            s.git("merge -q pefleet/fix");
            s.run("tick");
            s.run("tick");
            assert!(s.has_left("fix"));
            assert!(read(&notes).contains(report));
            assert!(s.run("issues --project-sync").contains("Building"));
        });
    }
}
