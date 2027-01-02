//! A real producer. Only the ignored tests need a disposable Rust peer.
use super::{Scene, examples, play_on_one_terminal, write};
use crate::common::{read, script};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

fn setup(s: &mut Scene) -> PathBuf {
    s.set("CODEX_THREAD_ID", "original");
    let dir = s.stage.dir.join("state/pehq");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    for kind in ["review", "question", "wait"] {
        write(&s.dir().join(kind), &examples()[kind]["card"].to_string());
    }
    dir
}

fn fake(s: &mut Scene) -> PathBuf {
    let dir = setup(s);
    for op in ["register", "subscribe"] {
        script(
            &dir.join(op),
            &format!("#!/bin/sh\n/bin/cat > {op}.in\n/bin/cat {op}.out"),
        );
    }
    write(
        &dir.join("register.out"),
        r#"{"v":1,"type":"registered","producer":"studio","cardId":"label","revision":1,"status":"accepted"}"#,
    );
    s.run("card --external init studio");
    dir
}
const REGISTER: &str = "card --external register question";
const SYNC: &str = "card --external sync";
const TAKE: &str = "card --external take label 1";
const INBOX: &str = "inbox --here --external";

fn batch() -> Value {
    json!({"v":1,"type":"batch","producer":"studio","next":"page",
    "events":[{"v":1,"type":"answered","producer":"studio","sequence":1,"eventId":"one",
    "cardId":"label","revision":1,"answer":{"text":"sample reply"}}]})
}

#[test]
fn restart_replays_without_a_second_answer_store() {
    play_on_one_terminal(|s| {
        s.refused(REGISTER);
        let dir = fake(s);
        let lease = pefleet::flock::reader(&dir.join("consumer.lock"), true).unwrap();
        s.refused(REGISTER);
        assert!(!dir.join("register.in").exists());
        drop(lease);
        s.run(REGISTER);
        assert_eq!(
            serde_json::from_str::<Value>(&read(&dir.join("register.in"))).unwrap(),
            examples()["question"]
        );
        let reply = dir.join("subscribe.out");
        write(&reply, &batch().to_string());
        s.run(SYNC);
        assert!(s.run(INBOX).contains("pending"));
        s.set("CODEX_THREAD_ID", "wrong");
        assert!(!s.refused(TAKE).contains("sample reply"));
        s.set("CODEX_THREAD_ID", "original");
        assert!(s.run(TAKE).contains("sample reply"));
        s.refused(TAKE);
        assert!(s.run(INBOX).contains("taken"));
        let ledger = read(&dir.join("ledger.json"));
        assert!(
            !ledger.is_empty() && !ledger.contains("sample reply") && !ledger.contains("caption")
        );
        assert!(super::super::cards_in(&s.stage.dir.join("state/cards")).is_empty());
        write(
            &reply,
            r#"{"v":1,"type":"error","code":"cursor_expired","detail":"Expired"}"#,
        );
        s.refused(SYNC);
        let mut changed = batch();
        changed["events"][0]["answer"]["text"] = json!("different");
        write(&reply, &changed.to_string());
        s.refused(SYNC);
        write(&reply, &batch().to_string());
        s.run(SYNC);
        s.refused(TAKE);
    });
}

#[test]
fn bad_pages_and_uncertain_registration_do_not_consume_anything() {
    play_on_one_terminal(|s| {
        let dir = fake(s);
        let ok = read(&dir.join("register.out"));
        write(&dir.join("register.out"), "");
        s.refused(REGISTER);
        write(&dir.join("register.out"), &ok);
        s.run(REGISTER);
        let page = batch().to_string();
        let launcher = dir.join("subscribe");
        let original = read(&launcher);
        write(&launcher, &format!("{original}\n"));
        s.refused(SYNC);
        assert!(!dir.join("subscribe.in").exists());
        write(&launcher, &original);
        for bad in [
            page.replace("studio", "other"),
            page.replace("label", "foreign"),
            page.replace("\"sequence\":1", "\"sequence\":2"),
            page.replace("\"v\":1", "\"v\":1,\"v\":1"),
            page.replace("\"next\"", "\"extra\":1,\"next\""),
            page.replace("\"text\"", "\"decision\""),
            "".into(),
        ] {
            write(&dir.join("subscribe.out"), &bad);
            s.refused(SYNC);
            assert!(read(&dir.join("subscribe.in")).contains("\"after\":null"));
        }
        write(&dir.join("subscribe.out"), &page);
        s.run(SYNC);
        write(&dir.join("subscribe.out"), "");
        s.refused(TAKE);
        assert!(s.run(INBOX).contains("pending"));
    });
}

fn launcher(dir: &Path, bin: &Path, op: &str, authority: Value) {
    let mode = if matches!(op, "append" | "history" | "inbox") {
        op
    } else if op == "human" || op == "other" {
        "respond"
    } else {
        "request"
    };
    let bin = bin.to_str().unwrap().replace('\'', "'\"'\"'");
    script(
        &dir.join(op),
        &format!(
            "#!/bin/sh\nset -eu\ntest -f store\nexec '{bin}' store {mode} 3<<'END'\n{authority}\nEND"
        ),
    );
}
fn answer(dir: &Path, who: &str, id: &str, rev: u64, answer: Value) -> Value {
    let body = json!({"v":1,"type":"respond","producer":"studio","cardId":id,"revision":rev,"answer":answer});
    invoke(dir, who, body)
}
fn invoke(dir: &Path, who: &str, body: Value) -> Value {
    write(&dir.join("input"), &body.to_string());
    let output = std::process::Command::new(dir.join(who))
        .current_dir(dir)
        .stdin(fs::File::open(dir.join("input")).unwrap())
        .output()
        .unwrap();
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
#[ignore = "set PEHQ_TEST_BIN to the pinned disposable Rust build"]
fn rust_peer() {
    let bin = PathBuf::from(std::env::var_os("PEHQ_TEST_BIN").unwrap());
    assert!(bin.is_absolute());
    play_on_one_terminal(|s| {
        let dir = setup(s);
        write(&dir.join("store"), "");
        launcher(
            &dir,
            &bin,
            "register",
            json!({"principal":"editor","producer":"studio","grants":["cards:write"],"audience":["reader"]}),
        );
        launcher(
            &dir,
            &bin,
            "subscribe",
            json!({"principal":"editor","producer":"studio","grants":["answers:read"]}),
        );
        for (name, principal) in [("other", "wrong"), ("human", "reader")] {
            launcher(
                &dir,
                &bin,
                name,
                json!({"principal":principal,"producer":"studio","grants":["answers:write"],"role":"human"}),
            );
        }
        s.run("card --external init studio");
        assert!(s.run(REGISTER).contains("accepted"));
        assert!(s.run(REGISTER).contains("duplicate"));
        let yes = json!({"text":"yes"});
        assert_eq!(
            answer(&dir, "other", "label", 1, yes.clone())["code"],
            "forbidden"
        );
        assert_eq!(answer(&dir, "human", "label", 1, yes)["saved"], true);
        s.run(SYNC);
        s.set("CODEX_THREAD_ID", "wrong");
        s.refused(TAKE);
        s.set("CODEX_THREAD_ID", "original");
        assert!(s.run(TAKE).contains("\"text\":\"yes\""));
        s.run(SYNC);
        s.refused(TAKE);
        write(&s.dir().join("chat"), r#"{"message":"msg1","choice":"no"}"#);
        assert!(
            s.run("card --external reconcile label 1 chat")
                .contains("held")
        );
        s.run("card --external register wait");
        assert_eq!(
            answer(&dir, "human", "paper", 1, json!({"text":"go"}))["code"],
            "invalid"
        );
        s.run("add a A");
        s.edit("a", "status", json!("park"));
        s.edit("a", "parked_at", json!(10));
        let before = s.goal("a");
        let result = s.run("card --external register review --goal a");
        assert!(result.contains(&format!("g{}", before["wait_id"].as_str().unwrap())));
        timeline(&dir, &bin, &result);
        let mut revised = examples()["review"]["card"].clone();
        revised["revision"] = json!(2);
        write(&s.dir().join("revision"), &revised.to_string());
        s.run("card --external register revision --goal a");
        let yes = json!({"decision":"approve"});
        assert_eq!(
            answer(&dir, "human", "proof", 1, yes.clone())["code"],
            "invalid"
        );
        assert_eq!(answer(&dir, "human", "proof", 2, yes)["saved"], true);
        fs::rename(dir.join("store"), dir.join("away")).unwrap();
        s.refused(SYNC);
        assert!(s.run(INBOX).contains("held"));
        fs::rename(dir.join("away"), dir.join("store")).unwrap();
        s.run(SYNC);
        assert_eq!(s.goal("a"), before);
        s.edit("a", "parked_at", json!(11));
        s.refused("card --external take proof 2");
        assert!(s.run(INBOX).contains("stale"));
    });
}

#[test]
fn only_one_reservation_survives_a_restart_and_drain() {
    play_on_one_terminal(|s| {
        let dir = fake(s);
        s.run(REGISTER);
        write(&dir.join("subscribe.out"), &batch().to_string());
        s.run(SYNC);
        s.run("card --external drain");
        s.refused(REGISTER);
        s.run(TAKE);
        let cmd = "card --external reconcile label 1 chat";
        let input = s.dir().join("chat");
        write(&input, r#"{"scope":"reply"}"#);
        let first: Value = serde_json::from_str(&s.run(cmd)).unwrap();
        let snapshot = &first["snapshot"];
        write(
            &input,
            &json!({"scope":"reply","snapshot":snapshot,"message":"one","choice":"sample reply"})
                .to_string(),
        );
        let reserved: Value = serde_json::from_str(&s.run(cmd)).unwrap();
        assert!(reserved["reservation"].is_string());
        assert!(s.run(cmd).contains("check"));
        write(
            &input,
            &json!({"scope":"reply","snapshot":snapshot,"complete":reserved["reservation"]})
                .to_string(),
        );
        assert!(s.run(cmd).contains("applied"));
        assert!(s.run(INBOX).contains("applied"));
        write(&input, r#"{"message":"late","choice":"correction"}"#);
        let held = s.run(cmd);
        assert!(held.contains("held") && held.contains("applied"));
        fs::remove_file(dir.join("ledger.json")).unwrap();
        s.refused("card --external init studio");
    });
}

fn timeline(dir: &Path, bin: &Path, registration: &str) {
    let binding: Value = serde_json::from_str(registration).unwrap();
    let goal = json!({"incarnation":binding["goalId"],"name":"Sample"});
    let authority = json!({"principal":"editor","producer":"studio","grants":["timeline:write","timeline:read"],
        "goalId":binding["goalId"],"goal":goal,"audiences":["editors"],"complete":true});
    launcher(dir, bin, "append", authority.clone());
    launcher(dir, bin, "history", authority);
    // Supply a separate synthetic proposal, never a derived human answer.
    let (question, choices) = if binding["cardId"] == "proof" {
        ("Which cover?", ["blue", "gray"])
    } else {
        ("Which caption?", ["North Trail", "Map"])
    };
    let note = json!({"v":2,"producer":"studio","goal":goal,"audience":"editors","eventId":"note",
        "cardId":binding["cardId"],"revision":binding["revision"],"occurredAt":"2027-01-01T00:00:00.000Z",
        "recordedAt":"2027-01-01T00:00:00.000Z","data":{
            "kind":"proposal","scope":"proof","validity":"This proof only","question":question,
            "purpose":"Test printing","impact":"Change the proof",
            "options":[{"choice":choices[0],"tradeoff":"More ink"},{"choice":choices[1],"tradeoff":"Less detail"}],
            "evidence":["Preview"],"uncertainty":"Print quality","aiRecommendation":choices[0],"replacement":null}});
    assert_eq!(invoke(dir, "append", note.clone())["status"], "appended");
    assert_eq!(
        invoke(dir, "history", json!({"v":2,"type":"history"}))["history"],
        json!([note])
    );
}

#[test]
#[ignore = "set PEHQ_TEST_BIN to the disposable inbox and admission build"]
fn rust_inbox() {
    let bin = PathBuf::from(std::env::var_os("PEHQ_TEST_BIN").unwrap());
    assert!(bin.is_absolute());
    play_on_one_terminal(|s| {
        let dir = setup(s);
        write(&dir.join("store"), "");
        launcher(
            &dir,
            &bin,
            "register",
            json!({"principal":"editor","producer":"studio","grants":["cards:write"],"audience":["reader"]}),
        );
        launcher(
            &dir,
            &bin,
            "subscribe",
            json!({"principal":"editor","producer":"studio","grants":["answers:read"]}),
        );
        s.run("card --external init studio");
        s.run("add a A");
        s.edit("a", "status", json!("park"));
        s.edit("a", "parked_at", json!(10));
        let mut bad = examples()["question"]["card"].clone();
        bad["context"] = json!("see above");
        write(&s.dir().join("bad"), &bad.to_string());
        let why = s.refused("card --external register bad --goal a");
        assert!(
            why.contains("needs_changes") && why.contains("context"),
            "{why}"
        );
        let result = s.run("card --external register question --goal a");
        let registration: Value = serde_json::from_str(&result).unwrap();
        let goal = &registration["goalId"];
        launcher(
            &dir,
            &bin,
            "inbox",
            json!({"principal":"reader","producer":"studio","role":"human","grants":["cards:read","answers:write","timeline:read"],"goalId":goal,"audiences":["editors"],"complete":true}),
        );
        let view = |keys: &str| {
            write(&dir.join("keys"), keys);
            let out = std::process::Command::new(dir.join("inbox"))
                .current_dir(&dir)
                .stdin(fs::File::open(dir.join("keys")).unwrap())
                .output()
                .unwrap();
            assert!(out.status.success());
            String::from_utf8(out.stdout).unwrap()
        };
        let output = view("1\nNorth Trail\nsend\nh\nq\n");
        assert!(
            output.contains("Returns: 1")
                && output.contains("Saved.")
                && output.contains("incomplete"),
            "{output}"
        );
        s.run(SYNC);
        assert!(s.run(TAKE).contains("North Trail"));
        assert!(
            s.run("card --external take label 1 --again")
                .contains("North Trail")
        );
        s.run(SYNC);
        s.refused(TAKE);
        timeline(&dir, &bin, &result);
        let shown = view("h\nq\n");
        assert!(
            shown.contains("label r1")
                && shown.contains("proposal")
                && shown.contains(goal.as_str().unwrap()),
            "{shown}"
        );
    });
}

#[test]
fn a_changed_tail_blocks_delivery_even_when_the_requested_event_matches() {
    play_on_one_terminal(|s| {
        let dir = fake(s);
        s.run(REGISTER);
        let mut second = examples()["question"]["card"].clone();
        second["id"] = json!("second");
        write(&s.dir().join("second"), &second.to_string());
        let response = dir.join("register.out");
        write(&response, &read(&response).replace("label", "second"));
        s.run("card --external register second");
        let mut both = batch();
        let mut later = both["events"][0].clone();
        later["sequence"] = json!(2);
        later["cardId"] = json!("second");
        later["eventId"] = json!("two");
        both["events"].as_array_mut().unwrap().push(later);
        let page = dir.join("subscribe.out");
        write(&page, &both.to_string());
        s.run(SYNC);
        let before = read(&dir.join("ledger.json"));
        both["events"][1]["answer"]["text"] = json!("changed");
        write(&page, &both.to_string());
        assert!(!s.refused(TAKE).contains("sample reply"));
        assert_eq!(before, read(&dir.join("ledger.json")));
    });
}

#[test]
fn hold_before_collection_preserves_access_to_the_original_reply() {
    play_on_one_terminal(|s| {
        let dir = fake(s);
        s.run(REGISTER);
        write(&dir.join("subscribe.out"), &batch().to_string());
        s.run(SYNC);
        write(
            &s.dir().join("chat"),
            r#"{"message":"conflict","choice":"another answer"}"#,
        );
        let cmd = "card --external reconcile label 1 chat";
        assert!(s.run(cmd).contains("held"));
        assert!(s.run(TAKE).contains("sample reply"));
        s.refused(TAKE);
        assert!(s.run(INBOX).contains("held"));
        write(&s.dir().join("chat"), r#"{"scope":"reply"}"#);
        assert!(s.run(cmd).contains("held"));
    });
}

#[test]
fn an_uncertain_revision_does_not_discard_a_reply_to_its_predecessor() {
    play_on_one_terminal(|s| {
        let dir = fake(s);
        s.run(REGISTER);
        let mut card = examples()["question"]["card"].clone();
        card["revision"] = json!(2);
        write(&s.dir().join("question"), &card.to_string());
        let page = dir.join("subscribe.out");
        let mut empty = batch();
        empty["events"] = json!([]);
        empty["next"] = json!("zero");
        write(&page, &empty.to_string());
        write(&dir.join("register.out"), "");
        s.refused(REGISTER);
        write(&page, &batch().to_string());
        s.run(SYNC);
        s.refused(TAKE);
        write(
            &dir.join("register.out"),
            r#"{"v":1,"type":"error","code":"needs_changes","detail":"Check impact"}"#,
        );
        assert!(s.refused(REGISTER).contains("needs_changes"));
        assert!(s.run(TAKE).contains("sample reply"));
    });
}

#[test]
fn a_lost_receipt_at_a_past_stop_does_not_block_the_stream() {
    play_on_one_terminal(|s| {
        let dir = fake(s);
        s.run("add a A");
        s.edit("a", "status", json!("park"));
        s.edit("a", "parked_at", json!(10));
        let response = dir.join("register.out");
        let ok = read(&response);
        write(&response, "");
        s.refused("card --external register question --goal a");
        s.edit("a", "parked_at", json!(11));
        let mut second = examples()["question"]["card"].clone();
        second["id"] = json!("second");
        write(&s.dir().join("second"), &second.to_string());
        write(&response, &ok.replace("label", "second"));
        s.run("card --external register second");
        let mut both = batch();
        let mut later = both["events"][0].clone();
        later["sequence"] = json!(2);
        later["cardId"] = json!("second");
        later["eventId"] = json!("two");
        both["events"].as_array_mut().unwrap().push(later);
        write(&dir.join("subscribe.out"), &both.to_string());
        assert!(s.run(SYNC).contains("stale"));
        s.refused(TAKE);
        assert!(
            s.run("card --external take second 1")
                .contains("sample reply")
        );
    });
}

#[test]
fn a_damaged_queue_cannot_bind_a_reader_or_consume_an_answer() {
    play_on_one_terminal(|s| {
        let dir = setup(s);
        for op in ["register", "subscribe"] {
            script(&dir.join(op), "#!/bin/sh\nexit 1");
        }
        let path = s.home().join("queue.json");
        let original = read(&path);
        write(&path, "{");
        s.refused("card --external init studio");
        write(&path, &original);
        let dir = fake(s);
        s.run(REGISTER);
        write(&dir.join("subscribe.out"), &batch().to_string());
        s.run(SYNC);
        write(&path, "{");
        s.refused(TAKE);
        write(&path, &original);
        assert!(s.run(TAKE).contains("sample reply"));
    });
}

mod producer;

mod migration;
