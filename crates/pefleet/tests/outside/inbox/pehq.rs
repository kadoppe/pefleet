//! Only synthetic scenes. The two peers exchange JSON values and have no access to a queue.
use super::{
    Scene, answer_in_the_file, goal_at_gate, inbox, play_on_one_terminal, the_card, write,
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs};

const V: u64 = 1;

fn examples() -> Value {
    serde_json::from_str(include_str!("pehq-v1.json")).unwrap()
}

const APPROVE: &str = "Use blue for one internal proof only.";
const DECLINE: &str = "Keep the gray cover for this proof.";
const CONDITION: &str = "Matte stock count exceeds zero.";

// Independent inputs to the real writer. Only these reviewed summaries may leave the scene.
fn caption() -> Value {
    json!({"title":"What caption should appear below the sample map?",
        "purpose":"The draft has room for one short line.",
        "about":"The preview fits 24 letters.", "progress":"Preview ready",
        "obstacle":"Only one line fits", "waits":"Draft awaits caption",
        "decide":"The editor will use the reply in the draft.",
        "recommend":"Use North Trail to match the legend.", "reason":"Matches the legend",
        "unsure":"Long captions wrap.", "more":["private-reference"]})
}

fn cover() -> Value {
    json!({"title":"Accept the blue cover for the sample booklet?",
        "purpose":"The next internal proof needs one cover color.",
        "about":"The blue sample passed the contrast check.", "progress":"Contrast checked",
        "obstacle":"Color undecided", "waits":"Proof awaits a color",
        "decide":format!("{APPROVE} {DECLINE}"),
        "recommend":"Choose blue for the tested contrast.", "reason":"Contrast tested",
        "unsure":"Print color may differ from the preview."})
}

fn paper() -> Value {
    json!({"title":"Printing awaits sample paper", "purpose":"The proof requires matte stock.",
        "about":"The stock count is zero.", "progress":"Stock counted",
        "obstacle":"No paper", "waits":"Printing needs paper",
        "wait_only":true, "until":"goal stock done", "unsure":"The proof may miss this print run."})
}

// A fixture projection, never a general filter for untrusted prose.
fn project(saved: &Value, revision: u64) -> Option<Value> {
    if !saved["to"].is_null()
        || !saved["with"].is_null()
        || !saved["pick"].is_null()
        || !saved["yes"].is_null()
        || !saved["blocks"].is_null()
        || !saved["options"].is_null()
        || !saved["answers"].is_null()
        || !(1..=9_007_199_254_740_991).contains(&revision)
    {
        return None;
    }
    let (id, approved, intent) = match (saved["stop"]["why"].as_str(), saved["wait_only"].as_bool())
    {
        (None | Some("park"), None) => (
            "label",
            caption(),
            json!({"kind":"question","response":"text",
            "effect":saved["decide"],"recommendation":saved["recommend"]}),
        ),
        (Some("gate"), None) if saved["commit"].is_string() => (
            "proof",
            cover(),
            json!({"kind":"review","response":"decision","approve":APPROVE,"decline":DECLINE,
                "recommendation":saved["recommend"]}),
        ),
        (Some("park"), Some(true)) => (
            "paper",
            paper(),
            json!({"kind":"wait","response":"none","condition":CONDITION}),
        ),
        _ => return None,
    };
    if !approved.as_object()?.iter().all(|(k, v)| saved[k] == *v) {
        return None;
    }
    Some(json!({"v":V,"type":"register","producer":"studio","card":{
        "id":id,"revision":revision,"title":saved["title"],"context":saved["purpose"],
        "evidence":[saved["about"]],"risk":saved["unsure"],"intent":intent}}))
}

fn observe(s: &Scene, expected: &str) {
    let (path, saved) = the_card(s);
    let snapshot = || {
        let verdicts = s.home().join("verdicts");
        let mut entries = Vec::new();
        if verdicts.exists() {
            for entry in fs::read_dir(verdicts).unwrap() {
                let path = entry.unwrap().path();
                if path.is_file() {
                    entries.push((path.clone(), fs::read(path).unwrap()));
                }
            }
        }
        entries.sort();
        (
            fs::read(&path).unwrap(),
            fs::read(s.home().join("queue.json")).unwrap(),
            entries,
        )
    };
    let before = snapshot();
    let mut marked = saved.clone();
    marked["extra"] = json!({"token":"private-token","path":"private-path"});
    marked["by"] = "private-session".into();
    marked["report"] = "private-report".into();
    let request = project(&marked, 1).expect("reviewed sample");
    let fixtures = examples();
    assert!(
        request == fixtures[expected],
        "unexpected disclosure or mapping"
    );
    assert_eq!(register(&request, None), Err("unavailable"));
    assert!(register(&request, Some(&fixtures[expected])).is_ok());
    for field in ["purpose", "about", "reason", "recommend", "title", "unsure"] {
        if saved["wait_only"] == true && matches!(field, "reason" | "recommend") {
            continue;
        }
        let mut changed = saved.clone();
        changed[field] = "private-text".into();
        assert!(project(&changed, 1).is_none());
    }
    assert!(before == snapshot(), "read changed local state");
}

#[test]
fn question_and_legacy_stay_local() {
    play_on_one_terminal(|s| {
        s.run("add unrelated private-prompt");
        write(&s.dir().join("draft"), &caption().to_string());
        s.run("card caption draft");
        observe(s, "question");
        let (path, mut saved) = the_card(s);
        saved["options"] = json!(["North", "South"]);
        saved["pick"] = json!(2);
        assert!(project(&saved, 1).is_none());
        let mut old = the_card(s).1;
        for key in ["purpose", "progress", "obstacle", "reason", "waits"] {
            old.as_object_mut().unwrap().remove(key);
        }
        write(&path, &old.to_string());
        assert!(project(&the_card(s).1, 1).is_none());
        assert!(inbox(s).contains("What caption"));
    });
}

#[test]
fn parked_question_and_condition_have_distinct_intents() {
    for (draft, kind) in [(caption(), "question"), (paper(), "wait")] {
        play_on_one_terminal(|s| {
            let mut draft = draft.clone();
            let purpose = draft.as_object_mut().unwrap().remove("purpose").unwrap();
            s.run(&format!(
                "add a private-prompt --purpose '{}'",
                purpose.as_str().unwrap()
            ));
            s.run("add stock Inventory");
            s.edit("a", "status", json!("park"));
            s.edit("a", "parked_at", json!(5));
            s.edit("a", "park_reason", json!("private-reason"));
            let path = s.dir().join("draft");
            draft["purpose"] = "different".into();
            write(&path, &draft.to_string());
            assert!(s.refused("card --goal a draft").contains("purpose"));
            draft.as_object_mut().unwrap().remove("purpose");
            write(&path, &draft.to_string());
            s.run("card --goal a draft");
            observe(s, kind);
            assert!(!inbox(s).contains("private-prompt"));
            answer_in_the_file(s);
            let (file, answered) = the_card(s);
            assert!(project(&answered, 1).is_none());
            assert!(the_card(s).1 == answered && file.exists());
            assert_eq!(s.status("a"), "park");
        });
    }
}

// One history per producer and card. Validate the reviewed request before admission.
#[derive(Default)]
struct History(Vec<Value>);
impl History {
    fn submit(&mut self, request: &Value, expected: &Value) -> Result<Value, &'static str> {
        let mut reply = register(request, Some(expected))?;
        let revision = request["card"]["revision"].as_u64().ok_or("invalid")?;
        if let Some(first) = self.0.first()
            && (first["producer"] != request["producer"]
                || first["card"]["id"] != request["card"]["id"])
        {
            return Err("forbidden");
        }
        if revision == self.0.len() as u64 + 1 {
            self.0.push(request.clone());
        } else if self.0.contains(request) {
            reply["status"] = "duplicate".into();
        } else {
            return Err("revision_conflict");
        }
        Ok(reply)
    }
}

// The stand-in only knows reviewed examples. It cannot validate arbitrary documents.
fn register(request: &Value, expected: Option<&Value>) -> Result<Value, &'static str> {
    let expected = expected.ok_or("unavailable")?;
    if request["v"] != V {
        return Err("unsupported_version");
    }
    if request != expected {
        return Err("invalid");
    }
    Ok(
        json!({"v":V,"type":"registered","producer":request["producer"],
        "cardId":request["card"]["id"],"revision":request["card"]["revision"],"status":"accepted"}),
    )
}

#[test]
fn review_is_bound_to_the_work_and_revision() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        let tip = s.tip("pefleet/search").trim().to_owned();
        write(&s.dir().join("draft"), &cover().to_string());
        s.run(&format!("card --goal search --commit {tip} draft"));
        observe(s, "review");
        let saved = the_card(s).1;
        assert_eq!(saved["commit"], tip);
        let request = project(&saved, 1).unwrap();
        let f = examples();
        assert!(register(&request, Some(&f["review"])).unwrap() == f["receipt"]);
        let mut client = Subscriber::studio(&f);
        client.receive(&f["first"], true).unwrap();
        let event = &client.pending["ink"];
        let binding = Binding {
            producer: request["producer"].clone(),
            card: request["card"]["id"].clone(),
            revision: request["card"]["revision"].as_u64().unwrap(),
            local: pefleet::cards::id(&serde_json::from_value(saved.clone()).unwrap()),
            stop: saved["stop"].clone(),
            tip: tip.clone(),
            files: saved["files"].clone(),
            allowed: true,
        };
        assert!(binding.current(event, &binding));
        assert!(!binding.current(&f["second"]["events"][0], &binding));
        s.git("-C ../repo.worktrees/search commit -q --allow-empty -m more");
        assert!(inbox(s).contains("The work has changed since"));
        for stale in [
            Binding {
                local: "replacement".into(),
                ..binding.clone()
            },
            Binding {
                revision: 2,
                ..binding.clone()
            },
            Binding {
                stop: Value::Null,
                ..binding.clone()
            },
            Binding {
                tip: s.tip("pefleet/search").trim().into(),
                ..binding.clone()
            },
            Binding {
                files: json!("changed"),
                ..binding.clone()
            },
            Binding {
                allowed: false,
                ..binding.clone()
            },
        ] {
            assert!(!binding.current(event, &stale));
        }
        assert_eq!(s.step("search"), "2/3 look");
    });
}

// Local evidence never appears in a registration or grants authority to an event.
#[derive(Clone, PartialEq)]
struct Binding {
    producer: Value,
    card: Value,
    local: String,
    revision: u64,
    stop: Value,
    tip: String,
    files: Value,
    allowed: bool,
}
impl Binding {
    fn current(&self, event: &Value, now: &Self) -> bool {
        self == now
            && now.allowed
            && !now.tip.is_empty()
            && event["revision"] == self.revision
            && event["producer"] == self.producer
            && event["cardId"] == self.card
    }
}

#[test]
fn invalid_or_unsupported_messages_cannot_replace_a_registration() {
    let f = examples();
    let expected = Some(&f["wait"]);
    assert_eq!(
        register(&f["invalid"]["missingEvidence"], expected),
        Err("invalid")
    );
    let mut request = f["wait"].clone();
    request["v"] = json!(99);
    assert_eq!(register(&request, expected), Err("unsupported_version"));
    request = f["wait"].clone();
    request["card"]["extra"] = json!(true);
    assert_eq!(register(&request, expected), Err("invalid"));
    let one = &f["wait"];
    let mut history = History::default();
    assert!(
        history
            .submit(&f["invalid"]["missingEvidence"], one)
            .is_err()
    );
    assert_eq!(history.submit(one, one).unwrap()["status"], "accepted");
    let mut next = one.clone();
    next["card"]["risk"] = "Stock may arrive late.".into();
    assert_eq!(
        history.submit(&next, &next).unwrap_err(),
        f["conflict"]["code"]
    );
    next["card"]["revision"] = 3.into();
    assert!(history.submit(&next, &next).is_err());
    next["card"]["revision"] = 2.into();
    assert_eq!(history.submit(&next, &next).unwrap()["status"], "accepted");
    let mut retry = one.clone();
    let fields = retry.as_object_mut().unwrap();
    let version = fields.remove("v").unwrap();
    fields.insert("v".into(), version);
    assert_eq!(history.submit(&retry, one).unwrap()["status"], "duplicate");
    assert_eq!(history.0.len(), 2);
}

fn valid_id(s: &str) -> bool {
    s.len() <= 64
        && s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}
fn valid_text(s: &str) -> bool {
    !s.trim().is_empty() && s.chars().count() <= 2048
}

// Script the producer-wide trace, including a crash between intake and checkpoint.
// No action executor. A historical answer remains in the ledger even when stale.
#[derive(Default)]
struct Subscriber {
    after: Value,
    position: u64,
    pending: BTreeMap<String, Value>,
    bindings: BTreeMap<(String, u64), String>,
}

impl Subscriber {
    fn studio(f: &Value) -> Self {
        let mut client = Self::default();
        for name in ["question", "review", "wait"] {
            let card = &f[name]["card"];
            client.bindings.insert(
                (
                    card["id"].as_str().unwrap().into(),
                    card["revision"].as_u64().unwrap(),
                ),
                card["intent"]["response"].as_str().unwrap().into(),
            );
        }
        client
    }
    fn poll(&self) -> Value {
        json!({"v":V,"type":"subscribe","producer":"studio","after":self.after})
    }

    fn receive(&mut self, batch: &Value, checkpoint: bool) -> Result<(), &'static str> {
        if batch["v"] != V {
            return Err("version");
        }
        if batch["type"] == "error"
            && batch["detail"].as_str().is_some_and(valid_text)
            && batch.as_object().unwrap().len() == 4
        {
            return match batch["code"].as_str() {
                Some("cursor_expired") => {
                    self.after = Value::Null;
                    self.position = 0;
                    Ok(())
                }
                Some("history_unavailable") => Err("reconcile"),
                Some("unavailable") => Err("retry unchanged"),
                _ => Err("stop"),
            };
        }
        let events = batch["events"].as_array().ok_or("batch")?;
        let next = batch["next"]
            .as_str()
            .filter(|s| valid_id(s))
            .ok_or("cursor")?;
        if events.len() > 100
            || batch
                != &json!({"v":V,"type":"batch","producer":"studio","next":next,"events":events})
        {
            return Err("batch");
        }
        let mut position = self.position;
        for event in events {
            position += 1;
            if event["sequence"] != position {
                return Err("gap");
            }
            let id = event["eventId"].as_str().ok_or("event")?;
            if let Some(old) = self.pending.get(id)
                && old != event
            {
                return Err("changed");
            }
            let card = event["cardId"].as_str().ok_or("card")?;
            let rev = event["revision"].as_u64().ok_or("revision")?;
            let answer = &event["answer"];
            let response = self.bindings.get(&(card.into(), rev)).ok_or("unknown")?;
            let fits = match response.as_str() {
                "text" => answer["text"].as_str().is_some_and(valid_text),
                "decision" => matches!(answer["decision"].as_str(), Some("approve" | "decline")),
                _ => false,
            };
            if !valid_id(id)
                || !fits
                || answer.as_object().unwrap().len() != 1
                || event
                    != &json!({"v":V,"type":"answered","producer":"studio","cardId":card,
                     "revision":rev,"sequence":position,"eventId":id,"answer":answer})
            {
                return Err("binding");
            }
            if self.pending.iter().any(|(key, old)| {
                key != id
                    && (old["sequence"] == position
                        || (old["cardId"] == card && old["revision"] == rev))
            }) {
                return Err("conflict");
            }
            self.pending
                .entry(id.into())
                .or_insert_with(|| event.clone());
        }
        if checkpoint {
            (self.after, self.position) = (batch["next"].clone(), position);
        }
        Ok(())
    }
}

#[test]
fn replay_after_disconnect_and_cursor_expiry_preserves_pending_answers() {
    let f = examples();
    let mut client = Subscriber::studio(&f);
    assert!(client.poll() == f["start"]);
    let valid_poll = |p: &Value| {
        p == &json!({"v":V,"type":"subscribe","producer":"studio","after":p["after"]})
            && (p["after"].is_null() || p["after"].as_str().is_some_and(valid_id))
    };
    assert!(valid_poll(&client.poll()));
    assert!(!valid_poll(&f["invalid"]["badCursor"]));
    client.receive(&f["first"], true).unwrap();
    assert!(client.poll() == f["resume"]);
    assert!(valid_poll(&client.poll()));
    for (code, outcome) in [
        ("history_unavailable", "reconcile"),
        ("unavailable", "retry unchanged"),
        ("unsupported_version", "stop"),
        ("forbidden", "stop"),
        ("invalid", "stop"),
        ("revision_conflict", "stop"),
    ] {
        let mut error = f["expired"].clone();
        error["code"] = code.into();
        assert_eq!(client.receive(&error, true), Err(outcome));
        assert!(client.poll() == f["resume"] && client.position == 1 && client.pending.len() == 1);
    }
    client.receive(&f["second"], false).unwrap();
    assert!(client.poll() == f["resume"]);
    assert_eq!(client.pending.len(), 2);
    client.receive(&f["second"], true).unwrap();
    assert_eq!(client.position, 2);
    let ledger = client.pending.clone();
    client.receive(&f["expired"], true).unwrap();
    assert!(client.poll() == f["start"]);
    let mut replay = f["second"].clone();
    replay["events"]
        .as_array_mut()
        .unwrap()
        .insert(0, f["first"]["events"][0].clone());
    client.receive(&replay, true).unwrap();
    replay["events"] = json!([]);
    client.receive(&replay, true).unwrap();
    assert_eq!(client.position, 2);
    assert!(client.pending == ledger);
}

#[test]
fn bad_events_stop_without_checkpointing() {
    let f = examples();
    let mut client = Subscriber::studio(&f);
    for bad in [&f["second"], &f["invalid"]["badAnswer"]] {
        assert!(client.receive(bad, true).is_err());
    }
    for (key, value) in [
        ("producer", json!("other")),
        ("cardId", json!("paper")),
        ("revision", json!(2)),
        ("eventId", json!("Invalid")),
        ("v", json!(2)),
        ("extra", json!(true)),
        ("answer", json!({"text":"yes"})),
    ] {
        let mut bad = f["first"].clone();
        bad["events"][0][key] = value;
        assert!(client.receive(&bad, true).is_err());
    }
    assert!(client.pending.is_empty());
    client.receive(&f["first"], false).unwrap();
    let mut changed = f["first"].clone();
    changed["events"][0]["answer"]["decision"] = "decline".into();
    assert_eq!(client.receive(&changed, true), Err("changed"));
    changed["events"][0]["eventId"] = "different".into();
    assert_eq!(client.receive(&changed, true), Err("conflict"));
    assert_eq!(client.position, 0);
    assert_eq!(client.pending.len(), 1);
}
mod local;
