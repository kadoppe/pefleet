use super::*;
use crate::common::script;
use std::os::unix::fs::PermissionsExt;

const ID: &str = "11111111-1111-4111-8111-111111111111";
const TEAM: &str = "22222222-2222-4222-8222-222222222222";
const STATE: &str = "33333333-3333-4333-8333-333333333333";
const ORG: &str = "44444444-4444-4444-8444-444444444444";
const URL: &str = "https://linear.app/demo/issue/DEV-1";
fn setup(s: &mut Scene, enabled: bool) {
    let home = s.home();
    script(
        &home.join("curl"),
        include_str!("../../../../../tests/fake-linear"),
    );
    let path = s.run_script("printf %s \"$PATH\"", &[]);
    s.set("PATH", &format!("{}:{path}", home.display()));
    s.set("PEFLEET_TRACKER", "tracker/linear");
    let key = home.join("key");
    write(&key, "lin_api_fixture\n");
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
    s.set("PEFLEET_LINEAR_KEY_FILE", key.to_str().unwrap());
    says(s, "policy.md", "Only reviewed work");
    says(s,"planned.json",&json!({"enabled":enabled,"project":ORG,"repository":TEAM,"field":"demo","option":STATE,"pipeline":"quick-trunk","policy":"Only reviewed work","fits":"Approved fixes"}).to_string());
    let issue = json!({"id":ID,"identifier":"DEV-1","team":{"id":TEAM},"state":{"id":STATE},"archivedAt":null,"trashed":false});
    let base = json!({"organization":{"id":ORG,"urlKey":"demo"},"viewer":{"id":ID,"active":true},"workflowState":{"id":STATE,"name":"Ready","team":{"id":TEAM,"name":"Developers","archivedAt":null},"archivedAt":null}});
    let mut page = base.clone();
    page["workflowState"]["issues"] =
        json!({"nodes":[issue],"pageInfo":{"hasNextPage":false,"endCursor":"last"}});
    says(s, "first", &json!({"data":page}).to_string());
    let mut lookup = base;
    lookup["issue"] = issue;
    says(s, "lookup", &json!({"data":lookup}).to_string());
}

#[test]
fn linear_matches_a_previous_link_across_renames_without_authorizing_work() {
    play_on_one_terminal(|s| {
        s.repository();
        tracker(s);
        let item = format!("linear:{ID}");
        says(
            s,
            "find",
            &issue(&json!({"item":item,"url":"https://linear.app/demo/issue/OLD-3"})).to_string(),
        );
        s.run(&format!("add earlier A {ADD}"));
        s.run("rm earlier");
        s.forget("PEFLEET_TRACKER");
        setup(s, false);
        let before = queue(s);
        for query in [
            format!("issues --planned --url {URL}/old-title --json"),
            "issues --planned --json".into(),
        ] {
            let text = s.run(&query);
            assert!(
                text.contains(&item)
                    && text.contains("earlier")
                    && text.contains("taken")
                    && text.contains(URL),
                "{text}"
            );
        }
        assert_eq!(queue(s), before);
    });
}

#[test]
fn linear_preview_blocks_new_work_even_when_enabled() {
    play_on_one_terminal(|s| {
        s.repository();
        setup(s, true);
        s.set("PEFLEET_TRACKER_PEOPLE", &format!("linear:{ID}"));
        let text = s.run("issues --planned");
        assert!(!text.contains("provisional"));
        assert!(
            text.contains(URL) && text.contains("history") && text.contains("blocked"),
            "{text}"
        );
        assert!(
            s.refused(&format!("add new A --fits approved --from {URL}"))
                .contains("history")
        );
        let _daemon = s.daemon();
        s.wait_until("blocked scan", || {
            s.home().join("planned-report.json").exists()
        });
        assert!(read(&s.home().join("planned-report.json")).contains("history"));
        assert_eq!(queue(s)["goals"], json!([]));
    });
}

#[test]
fn linear_disabled_and_foreign_reads_do_not_send_the_key() {
    play_on_one_terminal(|s| {
        s.repository();
        setup(s, false);
        assert_eq!(s.daemon().ends(), Some(0));
        for url in [
            "https://linear.app.evil/demo/issue/DEV-1",
            "https://linear.app/other/issue/DEV-1",
            "https://linear.app/demo/issue/DEV-1/%2e.",
        ] {
            assert!(
                s.refused(&format!("issues --planned --url {url}"))
                    .contains("workspace")
            );
        }
        assert!(!s.home().join("calls").exists());
    });
}

#[test]
fn linear_reads_every_page_and_rejects_stalled_or_interrupted_scans() {
    play_on_one_terminal(|s| {
        s.repository();
        setup(s, false);
        let page = read(&s.home().join("first"));
        says(s, "second", &page);
        let mut first: Value = serde_json::from_str(&page).unwrap();
        let issues = &mut first["data"]["workflowState"]["issues"];
        issues["nodes"][0]["id"] = json!(ORG);
        issues["nodes"][0]["identifier"] = json!("DEV-2");
        issues["pageInfo"] = json!({"hasNextPage":true,"endCursor":"more"});
        says(s, "first", &first.to_string());
        let text = s.run("issues --planned");
        assert!(text.contains("DEV-1") && text.contains("DEV-2"), "{text}");
        check_bad_pages(s, &page);
    });
}

fn check_bad_pages(s: &Scene, page: &str) {
    let mut moved: Value = serde_json::from_str(page).unwrap();
    moved["data"]["workflowState"]["issues"]["nodes"][0]["state"]["id"] = json!(TEAM);
    says(s, "second", &moved.to_string());
    assert!(s.refused("issues --planned").contains("workflow state"));
    let mut stalled: Value = serde_json::from_str(page).unwrap();
    stalled["data"]["workflowState"]["issues"]["pageInfo"]["endCursor"] = json!("more");
    says(s, "second", &stalled.to_string());
    assert!(s.refused("issues --planned").contains("incomplete"));
    says(s, "second", "{");
    let error = s.refused("issues --planned");
    assert!(!error.contains("DEV-2") && !error.contains("lin_api_fixture"));
}

#[test]
fn linear_does_not_report_an_old_selection_when_the_binding_changes() {
    play_on_one_terminal(|s| {
        s.repository();
        setup(s, false);
        let changed = read(&s.home().join("planned.json")).replace(STATE, ID);
        says(s, "replace-binding", &changed);
        assert!(s.refused("issues --planned").contains("binding changed"));
    });
}
