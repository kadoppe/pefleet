use super::*;

const URL: &str = "https://github.com/o/r/issues/7";
const VIEW: &str =
    "inbox --here --proposal search https://github.com/o/r/issues/7#issuecomment-12 --by github:1";
const TARGET: &str = "inbox --here --proposal-target search";

fn stub(s: &Scene, name: &str) -> PathBuf {
    s.stage.stub.join(name)
}

fn target(s: &Scene) -> String {
    s.run(TARGET)
        .lines()
        .find_map(|line| {
            line.strip_prefix("pefleet propose ")
                .and_then(|rest| rest.strip_suffix(" approve"))
                .map(String::from)
        })
        .unwrap()
}

fn prepare(s: &mut Scene, action: &str) -> Value {
    goal_at_gate(s);
    s.edit("search", "from", json!({"item":"github:I","url":URL}));
    s.set("PEFLEET_GH", root().join("tests/fake-gh").to_str().unwrap());
    s.set("PEFLEET_TRACKER", "tracker/github");
    s.set("PEFLEET_GITHUB_ISSUES", "o/r");
    if action == "approve" {
        write_card(s, TITLE);
        s.run(&format!(
            "card --goal search --commit {} card.json",
            s.tip("pefleet/search").trim()
        ));
    }
    let key = target(s);
    assert_eq!(key.len(), 64);
    let comment = json!({"__typename":"IssueComment","id":"IC_12","url":format!("{URL}#issuecomment-12"),"author":{"__typename":"User","login":"ada","databaseId":1,"id":"U"},"isMinimized":false,"createdAt":"2026-01-01T00:00:00Z","lastEditedAt":null,"userContentEdits":{"totalCount":0},"body":format!("pefleet propose {key} {action}")});
    respond(s, &comment);
    comment
}

fn respond(s: &Scene, comment: &Value) {
    write(&stub(s,"gh-answer"),&json!({"data":{"repository":{"nameWithOwner":"o/r","issue":{"__typename":"Issue","id":"I","url":URL,"comments":{"nodes":[comment],"pageInfo":{"hasPreviousPage":false,"startCursor":null}}}}}}).to_string());
}

fn calls(s: &Scene) -> usize {
    read(&stub(s, "gh-input.log")).lines().count()
}

#[test]
fn proposal_only_a_local_yes_advances_once() {
    play_on_one_terminal(|s| {
        prepare(s, "approve");
        let mut daemon = waiting_daemon(s);
        assert!(s.refused(VIEW).contains("personal terminal"));
        inbox(s);
        assert!(!stub(s, "gh-input.log").exists());
        {
            let (mut view, _child) = s.view(VIEW);
            view.wait_until_it_shows("Proposal: approve");
            view.wait_until_it_shows("github:1");
            assert_eq!(calls(s), 1);
            assert_eq!(s.step("search"), "2/3 look");
            assert!(!s.home().join("verdicts/applied").exists());
            send(&mut view, "q");
        }
        super::answers::stop_between_card_writes(s, &mut daemon);
        let (mut other, _second) = s.view(VIEW);
        other.wait_until_it_shows("Proposal: approve");
        let (mut view, _child) = s.view(VIEW);
        view.wait_until_it_shows("Proposal: approve");
        say_yes(&mut view, "Next: again.");
        let waiting = other.wait_until_it_shows("The next round applies it.");
        assert!(!waiting.contains("u take back"), "{waiting}");
        daemon.signal(libc::SIGCONT);
        s.wait_until("local verdict", || s.step("search") == "3/3 again");
        assert_eq!(calls(s), 4);
        refused_view(s);
        assert_eq!(s.step("search"), "3/3 again");
    });
}

fn refused_view(s: &Scene) {
    let (_view, _child) = s.view(VIEW);
    let path = stub(s, &format!("{}.said", VIEW.replace('/', "_")));
    s.wait_until("invalid proposal", || read(&path).contains("Cannot verify"));
    assert!(!read(&path).contains("private"));
}

#[test]
fn proposal_requires_the_author_stop_revision_and_original_comment() {
    play_on_one_terminal(|s| {
        let original = prepare(s, "approve");
        let _daemon = waiting_daemon(s);
        for (key, value) in [
            (
                "author",
                json!({"__typename":"User","login":"ada","databaseId":2,"id":"U2"}),
            ),
            ("lastEditedAt", json!("2026-01-02T00:00:00Z")),
            ("body", json!("private")),
        ] {
            let mut changed = original.clone();
            changed[key] = value;
            respond(s, &changed);
            refused_view(s);
        }
        respond(s, &original);
        let (mut view, _child) = s.view(VIEW);
        view.wait_until_it_shows("Proposal: approve");
        let mut edited = original.clone();
        edited["userContentEdits"]["totalCount"] = 1.into();
        respond(s, &edited);
        say_yes(&mut view, "Next: again.");
        view.wait_until_it_shows("Cannot verify");
        respond(s, &original);
        {
            let (mut another, _child) = s.view(VIEW);
            another.wait_until_it_shows("Proposal: approve");
            write(&stub(s, "gh-answer"), "{}");
            say_yes(&mut another, "Next: again.");
            another.wait_until_it_shows("Cannot verify");
        }
        respond(s, &original);
        let since = s.goal("search")["gate_since"].clone();
        s.edit("search", "gate_since", json!(1));
        refused_view(s);
        s.edit("search", "gate_since", since);
        assert_eq!(
            target(s),
            original["body"]
                .as_str()
                .unwrap()
                .split_whitespace()
                .nth(2)
                .unwrap()
        );
        s.git("-C ../repo.worktrees/search commit -q --allow-empty -m newer");
        refused_view(s);
        assert_eq!(s.step("search"), "2/3 look");
        assert!(!s.home().join("verdicts/applied").exists());
    });
}

#[test]
fn proposal_rejection_needs_local_feedback() {
    play_on_one_terminal(|s| {
        let mut comment = prepare(s, "reject");
        let mut steps = s.goal("search")["steps"].clone();
        steps[0]["done_when"] = json!({"artifacts":["work.txt"]});
        s.edit("search", "steps", steps);
        let file = PathBuf::from(s.goal("search")["workdir"].as_str().unwrap()).join("work.txt");
        write(&file, "first");
        comment["body"] = format!("pefleet propose {} reject", target(s)).into();
        respond(s, &comment);
        let mut daemon = waiting_daemon(s);
        fs::create_dir_all(s.stage.dir.join("state/cards")).unwrap();
        super::answers::stop_between_card_writes(s, &mut daemon);
        // The queue changes before the daemon moves the verdict into its archive.
        let archived = |place: &str| {
            fs::read_dir(s.home().join("verdicts").join(place))
                .ok()?
                .flatten()
                .map(|entry| entry.path())
                .find(|path| path.extension().is_some_and(|ext| ext == "json"))
        };
        {
            let (mut view, _child) = s.view(VIEW);
            view.wait_until_it_shows("Proposal: reject");
            send(&mut view, "n");
            view.wait_until_it_shows("Send search back to impl");
            send_later(&mut view, "Old feedback");
            send_later(&mut view, "\r");
            view.wait_until_it_shows("The next round applies it.");
            write(&file, "other");
            daemon.signal(libc::SIGCONT);
            s.wait_until("stale rejection ignored", || {
                archived("ignored").is_some()
            });
            assert_eq!(s.step("search"), "2/3 look");
        }
        comment["body"] = format!("pefleet propose {} reject", target(s)).into();
        respond(s, &comment);
        let (mut view, _child) = s.view(VIEW);
        view.wait_until_it_shows("Proposal: reject");
        send(&mut view, "n");
        view.wait_until_it_shows("Send search back to impl");
        send_later(&mut view, "Local correction");
        send_later(&mut view, "\r");
        s.wait_until("sent back", || s.step("search").starts_with("1/3"));
        s.wait_until("rejection archived", || archived("applied").is_some());
        let saved = archived("applied").unwrap();
        let verdict: Value = serde_json::from_str(&read(&saved)).unwrap();
        assert_eq!(verdict["feedback"], "Local correction");
        assert_eq!(verdict["verdict"], "proposal-reject");
        assert_eq!(calls(s), 4);
    });
}
