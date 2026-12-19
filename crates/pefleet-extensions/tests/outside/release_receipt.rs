use super::scene::{Goal, Said};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt};

const EXT: &str = "github/release-receipt";
const ISSUE: &str = "https://github.com/org/project/issues/42";
const TAG: &str = "v1.2.3";

fn release(kind: &str) -> Goal {
    let mut g = Goal::new();
    g.set.push(("GH_TOKEN", "stand-in".into()));
    g.set
        .push(("PEFLEET_SANDBOX", g.path("").display().to_string()));
    let first = g.tip("pefleet/a~1");
    let second = g.tip("pefleet/a");
    let mut commits = format!("{first},{second}");
    let state = if kind == "split" {
        "partial"
    } else {
        "complete"
    };
    match kind {
        "revert" => {
            g.git_in("a", &["revert", "--no-edit", &first]);
        }
        "undo" => {
            g.git_in("a", &["rm", "one.txt"]);
            g.git_in("a", &["commit", "-m", "undo"]);
        }
        "missing" => commits = "a".repeat(40),
        "backport" => {
            g.git_in("a", &["switch", "-c", "older", "main"]);
            g.git_in("a", &["cherry-pick", &second]);
            commits = g.tip("older");
        }
        _ => {}
    }
    let mut body = format!(
        "### Added\n\n- Search works. <!-- pefleet-receipt-v1 issue=42 commits={commits} state={state} -->"
    );
    if kind == "ambiguous" {
        body.push_str(&format!(
            "\n- Also this. <!-- pefleet-receipt-v1 issue=42 commits={first} state=complete -->"
        ));
    }
    fs::write(
        g.worktree().join("CHANGELOG.md"),
        format!("## 1.2.3 - 2026-01-02\n\n{body}\n\n## 1.2.2\nprivate sentinel"),
    )
    .unwrap();
    g.git_in("a", &["add", "CHANGELOG.md"]);
    g.git_in("a", &["commit", "-m", "release"]);
    let tip = g.git_in("a", &["rev-parse", "HEAD"]);
    let data = json!({"data":{"viewer":{"id":"U1","login":"maintainer"},"repository":{
        "databaseId":7,"nameWithOwner":"org/project","visibility":if kind=="private"{"PRIVATE"}else{"PUBLIC"},
        "issue":{"id":"I42","databaseId":88,"number":42,"url":ISSUE,"state":"OPEN","locked":false,"updatedAt":"2026-01-01T00:00:00Z","author":{"login":"someone"},
          "comments":{"nodes":[],"pageInfo":{"hasNextPage":false,"endCursor":null}}},
        "release":{"id":"R1","tagName":TAG,"isDraft":kind=="draft","isPrerelease":kind=="pre","publishedAt":"2026-01-02T00:00:00Z","url":"https://github.com/org/project/releases/tag/v1.2.3","description":body},
        "ref":{"target":{"__typename":"Tag","target":{"__typename":"Commit","oid":tip}}}
    }}});
    fs::write(g.stub("receipt.json"), data.to_string()).unwrap();
    fs::set_permissions(g.path("state"), fs::Permissions::from_mode(0o700)).unwrap();
    g
}

fn change(g: &Goal, path: &str, value: Value) {
    let file = g.stub("receipt.json");
    let mut data: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    *data.pointer_mut(path).unwrap() = value;
    fs::write(file, data.to_string()).unwrap();
}
fn preview(g: &Goal) -> Said {
    g.run_with_args(EXT, &["preview", ISSUE, TAG], b"")
}
fn post(g: &Goal, input: &[u8], close: bool) -> Said {
    let dir = g.path("state");
    let mut args = vec!["post", ISSUE, TAG, "--approve-comment"];
    if close {
        args.push("--approve-close");
    }
    args.extend(["--receipts", dir.to_str().unwrap()]);
    g.run_with_args(EXT, &args, input)
}
fn writes(g: &Goal) -> Vec<Value> {
    fs::read_to_string(g.stub("requests"))
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .filter(|v| v["query"].as_str().unwrap().contains("mutation"))
        .collect()
}
#[test]
fn uncertain_evidence_is_skipped() {
    for kind in [
        "draft",
        "pre",
        "private",
        "missing",
        "revert",
        "undo",
        "ambiguous",
    ] {
        let g = release(kind);
        preview(&g).answers(0, "skipped");
        assert!(writes(&g).is_empty());
    }
}
#[test]
fn split_work_stays_open() {
    let g = release("split");
    let p = preview(&g).answers(0, "ready");
    p.lacks("private sentinel").lacks("someone");
    let v: Value = serde_json::from_slice(&p.raw).unwrap();
    assert_eq!(
        v["body"],
        "Included in [v1.2.3](https://github.com/org/project/releases/tag/v1.2.3).\nPart of this issue shipped.\n\n```\nSearch works.\n```\n\n<!-- pefleet-release-v1 7 88 v1.2.3 -->"
    );
    post(&g, &p.raw, true).answers(20, "partial");
    assert!(writes(&g).is_empty());
    post(&g, &p.raw, false).answers(0, "posted");
    assert_eq!(writes(&g)[0]["variables"]["body"], v["body"]);
    assert_eq!(writes(&g).len(), 1);
}
#[test]
fn retry_after_a_lost_answer_finds_the_backport_on_page_two() {
    let g = release("backport");
    let p = preview(&g).answers(0, "ready");
    fs::write(g.stub("lost"), "").unwrap();
    post(&g, &p.raw, false).answers(20, "uncertain");
    change(
        &g,
        "/data/repository/issue/updatedAt",
        json!("2026-01-03T00:00:00Z"),
    );
    post(&g, &p.raw, false).answers(0, "already_posted");
    post(&g, &p.raw, true).answers(20, "stale");
    let p = preview(&g).answers(0, "ready");
    post(&g, &p.raw, true).answers(0, "closed");
    post(&g, &p.raw, true).answers(0, "already_closed");
    change(&g, "/data/repository/issue/state", json!("OPEN"));
    post(&g, &p.raw, true).answers(20, "reopened");
    assert_eq!(writes(&g).len(), 2);
}
#[test]
fn no_second_attempt_after_uncertain_writes() {
    for close in [false, true] {
        let g = release("complete");
        let p = preview(&g).answers(0, "ready");
        fs::write(g.stub(if close { "no-close" } else { "refuse" }), "").unwrap();
        for _ in 0..2 {
            post(&g, &p.raw, close).answers(20, "uncertain");
        }
        assert_eq!(writes(&g).len(), if close { 2 } else { 1 });
    }
}
#[test]
fn concurrent_posts_share_the_reservation() {
    let g = release("complete");
    let p = preview(&g).answers(0, "ready");
    std::thread::scope(|s| {
        let other = s.spawn(|| post(&g, &p.raw, false));
        post(&g, &p.raw, false).answers(0, "posted");
        other.join().unwrap().answers(0, "posted");
    });
    assert_eq!(writes(&g).len(), 1);
}
#[test]
fn no_authority_from_an_edited_preview_or_changed_facts() {
    let g = release("complete");
    let p = preview(&g).answers(0, "ready");
    g.run_with_args(EXT, &["post", ISSUE, TAG], &p.raw)
        .answers(1, "usage");
    post(
        &g,
        p.out
            .replace("Search works.", "private sentinel")
            .as_bytes(),
        false,
    )
    .answers(20, "stale");
    change(&g, "/data/viewer/id", json!("U2"));
    post(&g, &p.raw, false).answers(20, "stale");
    change(&g, "/data/viewer/id", json!("U1"));
    change(
        &g,
        "/data/repository/ref/target/target/oid",
        json!(g.base()),
    );
    post(&g, &p.raw, false).answers(20, "stale");
    assert!(writes(&g).is_empty());
}
#[test]
fn incomplete_or_forged_history_blocks_writes() {
    let g = release("complete");
    let p = preview(&g).answers(0, "ready");
    let v: Value = serde_json::from_slice(&p.raw).unwrap();
    change(
        &g,
        "/data/repository/issue/comments/nodes",
        json!([{"id":"C2","body":v["body"],"author":{"id":"U2"}}]),
    );
    post(&g, &p.raw, false).answers(20, "conflict");
    fs::write(g.stub("page-error"), "").unwrap();
    post(&g, &p.raw, false).answers(30, "unavailable");
    assert!(writes(&g).is_empty());
}
