//! Runs the rule data in `spec/`. `spec/README.md` describes the format.

use pefleet_kernel::card_times::{Kept, Record};
use pefleet_kernel::compare::compare;
use pefleet_kernel::insights::{Period, find};
use pefleet_kernel::json::same;
use pefleet_kernel::past::Past;
use pefleet_kernel::problems::{branch_clashes, problems, unknown_keys};
use pefleet_kernel::tidying::{BranchUse, Next};
use pefleet_kernel::waits::in_words;
use pefleet_kernel::*;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

const SPEC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    name: String,
    #[serde(default)]
    config: Config,
    now: i64,
    queue: Value,
    event: Value,
    #[serde(flatten)]
    expected: Expected,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Expected {
    change: BTreeMap<String, Change>,
    added: Vec<Value>,
    removed: Vec<String>,
    /// The IDs of all goals, if the order is another one afterwards
    order: Option<Vec<String>>,
    /// Keys beside `goals` that have another value after the event
    top: Map<String, Value>,
    /// Keys beside `goals` that are gone after the event
    top_unset: Vec<String>,
    #[serde(rename = "do")]
    effects: Vec<Value>,
    refuse: Option<Value>,
    moves: Option<Value>,
    own: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Change {
    set: Map<String, Value>,
    unset: Vec<String>,
}

/// `states.json`: one goal per state, and what an event does to it
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct States {
    now: i64,
    goals: BTreeMap<String, Value>,
    cases: Vec<StateCase>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StateCase {
    event: Value,
    states: Vec<String>,
    #[serde(flatten)]
    expected: Expected,
}

/// `views.json`: what a queue means to the caller, without an event
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct View {
    name: String,
    #[serde(default)]
    config: Config,
    now: i64,
    queue: Value,
    #[serde(default)]
    duty: BTreeMap<String, Value>,
    #[serde(default)]
    may_stray: BTreeMap<String, bool>,
    #[serde(default)]
    inbox_actions: BTreeMap<String, [bool; 2]>,
    watch_order: Option<Vec<String>>,
    /// `null` stands for none.
    #[serde(default, deserialize_with = "given")]
    next_check: Option<Value>,
    outlook: Option<Value>,
    /// What cleaning up has to do next
    #[serde(default)]
    tidy_next: BTreeMap<String, Value>,
    /// Who else uses the branch
    #[serde(default)]
    branch_use: BTreeMap<String, Value>,
    #[serde(default)]
    approved_at_the_end: BTreeMap<String, bool>,
    /// `null` stands for none.
    #[serde(default)]
    merged_commit: BTreeMap<String, Value>,
    #[serde(default)]
    may_have_pushed: BTreeMap<String, bool>,
    /// Is it too early to try again what did not work?
    #[serde(default)]
    kept_for_now: BTreeMap<String, bool>,
    openings: Option<Vec<Value>>,
    claimable: Option<Vec<String>>,
    #[serde(default)]
    waits_for: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    for_person: BTreeMap<String, Value>,
    #[serde(default)]
    turn: BTreeMap<String, Value>,
    #[serde(default)]
    waits_elsewhere: BTreeMap<String, Value>,
    #[serde(default)]
    gate_note: BTreeMap<String, Value>,
    #[serde(default)]
    waits: BTreeMap<String, Value>,
    #[serde(default)]
    holds_up: BTreeMap<String, Vec<String>>,
    order: Option<Vec<String>>,
    themes: Option<Value>,
    /// `null` stands for none.
    #[serde(default, deserialize_with = "given")]
    bottleneck: Option<Value>,
    #[serde(default)]
    times: BTreeMap<String, Value>,
    #[serde(default)]
    usage: BTreeMap<String, UsageView>,
}

/// What is known about the requests of a goal, and what follows for its steps
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UsageView {
    answers: usage::Answers,
    complete: bool,
    /// Pairs of a step and what it has used
    steps: Value,
}

fn given<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(from).map(Some)
}

/// `problems.json`: what is wrong with a queue
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Unsound {
    name: String,
    queue: Value,
    problems: Option<Vec<String>>,
    branch_clashes: Option<Vec<String>>,
    /// Those of the first goal
    unknown_keys: Option<Vec<String>>,
    unreadable: Option<String>,
}

#[test]
fn rule_data() {
    let mut wrong = Vec::new();
    let mut covered = BTreeSet::new();
    let mut count = 0;
    let mut files: Vec<_> = std::fs::read_dir(SPEC)
        .expect("there is a directory spec")
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    for file in files {
        let name = file.file_name().unwrap().to_str().unwrap().to_string();
        if [
            "views.json",
            "monitor.json",
            "wake.json",
            "reminder.json",
            "problems.json",
            "insights.json",
            "issues.json",
            "cards.json",
            "pipelines.json",
        ]
        .contains(&name.as_str())
        {
            continue; // these have a test of their own
        }
        let text = std::fs::read_to_string(&file).unwrap();
        let cases = if name == "states.json" {
            let states: States = serde_json::from_str(&text).expect(&name);
            expand(states)
        } else {
            serde_json::from_str(&text).expect(&name)
        };
        assert!(!cases.is_empty(), "{name} is empty");
        for case in cases {
            count += 1;
            covered.extend(states_of(&case));
            if let Err(why) = run(&case, &name) {
                wrong.push(format!("{name}: {}\n{why}", case.name));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {count} cases:\n\n{}",
        wrong.len(),
        wrong.join("\n\n")
    );
    check_coverage(&covered);
}

#[test]
fn view_data() {
    let text = std::fs::read_to_string(format!("{SPEC}/views.json")).unwrap();
    let views: Vec<View> = serde_json::from_str(&text).expect("views.json");
    assert!(!views.is_empty(), "views.json is empty");
    let wrong: Vec<String> = views.iter().flat_map(wrong_views).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

fn wrong_views(case: &View) -> Vec<String> {
    let queue = Queue::from_json(case.queue.clone()).expect(&case.name);
    let goal = |id: &str| {
        let goal = queue.goal(id);
        goal.unwrap_or_else(|| panic!("{}: there is no goal {id}", case.name))
    };
    let mut answers = Vec::new();
    for (id, expected) in &case.inbox_actions {
        let actual = [false, true].map(|opens| goal(id).allows_inbox_action(opens));
        answers.push((
            format!("inbox actions for {id}"),
            json!(expected),
            json!(actual),
        ));
    }
    for (id, duty) in &case.duty {
        answers.push((
            format!("duty of {id}"),
            duty.clone(),
            json!(goal(id).duty()),
        ));
    }
    for (id, may) in &case.may_stray {
        let answer = json!(goal(id).may_stray());
        answers.push((format!("may_stray of {id}"), json!(may), answer));
    }
    if let Some(order) = &case.watch_order {
        let answer = json!(queue.watch_order(&case.config, case.now));
        answers.push(("watch_order".into(), json!(order), answer));
    }
    if let Some(next) = &case.next_check {
        let answer = json!(queue.next_check().map(Goal::id));
        answers.push(("next_check".into(), next.clone(), answer));
    }
    if let Some(outlook) = &case.outlook {
        let found = queue.outlook(&case.config);
        let answer = json!({
            "busy": found.busy,
            "waiting_for_a_person": found.waiting_for_a_person,
            "summary": found.summary,
        });
        answers.push(("outlook".into(), outlook.clone(), answer));
    }
    for (id, next) in &case.tidy_next {
        let answer = match queue.tidy_next(goal(id)) {
            Next::Nothing => json!("nothing"),
            Next::Worktree => json!("worktree"),
            Next::Entry => json!("entry"),
            Next::Later(why) => json!({"later": why}),
            Next::Needed(by) => json!({"needed": by}),
            Next::Adopted => json!("adopted"),
        };
        answers.push((format!("tidy_next of {id}"), next.clone(), answer));
    }
    for (id, by) in &case.branch_use {
        let answer = match queue.branch_use(goal(id), &case.config) {
            BranchUse::Free => json!("free"),
            BranchUse::Unfinished(id) => json!({"unfinished": id}),
            BranchUse::Done(id) => json!({"done": id}),
        };
        answers.push((format!("branch_use of {id}"), by.clone(), answer));
    }
    for (what, expected, ask) in [
        (
            "approved_at_the_end",
            &case.approved_at_the_end,
            &Goal::approved_at_the_end as &dyn Fn(&Goal) -> bool,
        ),
        (
            "may_have_pushed",
            &case.may_have_pushed,
            &Goal::may_have_pushed,
        ),
        ("kept_for_now", &case.kept_for_now, &|goal| {
            goal.kept_for_now(&case.config, case.now)
        }),
    ] {
        for (id, expected) in expected {
            let answer = json!(ask(goal(id)));
            answers.push((format!("{what} of {id}"), json!(expected), answer));
        }
    }
    for (id, commit) in &case.merged_commit {
        let answer = json!(goal(id).merged_commit());
        answers.push((format!("merged_commit of {id}"), commit.clone(), answer));
    }
    if let Some(openings) = &case.openings {
        let found = queue.openings().expect(&case.name);
        let found = found.iter().map(|opening| {
            let gate = opening.record["gate"].clone();
            json!([opening.goal, gate, opening.at(), opening.status])
        });
        answers.push(("openings".into(), json!(openings), found.collect()));
    }
    if let Some(claimable) = &case.claimable {
        let found = queue.claimable(&case.config);
        let found: Vec<&str> = found.into_iter().map(Goal::id).collect();
        answers.push(("claimable".into(), json!(claimable), json!(found)));
    }
    for (id, reasons) in &case.waits_for {
        let next_round = queue.next_round(&case.config);
        let answer = in_words(&queue.waits_for(goal(id), &next_round, &case.config));
        answers.push((
            format!("waits_for of {id}"),
            json!(reasons.join(",")),
            json!(answer),
        ));
    }
    for (id, expected) in &case.for_person {
        let answer = json!(goal(id).for_person());
        answers.push((format!("for_person of {id}"), expected.clone(), answer));
    }
    for (id, expected) in &case.turn {
        let answer = json!(goal(id).turn(&case.config));
        answers.push((format!("turn of {id}"), expected.clone(), answer));
    }
    for (id, expected) in &case.waits_elsewhere {
        let answer = json!(goal(id).waits_elsewhere(
            &case.config,
            pefleet_kernel::follow::Moment {
                wall: case.now,
                sample: None
            }
        ));
        answers.push((format!("waits_elsewhere of {id}"), expected.clone(), answer));
    }
    for (id, note) in &case.gate_note {
        let answer = json!(goal(id).gate_note(&case.config));
        answers.push((format!("gate_note of {id}"), note.clone(), answer));
    }
    let waits = queue.waits(&case.config);
    for (id, expected) in &case.waits {
        let (_, on) = waits.all().find(|(goal, _)| goal.id() == id).expect(id);
        answers.push((format!("waits of {id}"), expected.clone(), json!(on)));
    }
    for (id, others) in &case.holds_up {
        let answer = json!(waits.holds_up(id));
        answers.push((format!("holds_up of {id}"), json!(others), answer));
    }
    if let Some(order) = &case.order {
        let order_found = queue.order(&case.config).into_iter();
        let answer: Vec<&str> = order_found.map(Goal::id).collect();
        answers.push(("order".into(), json!(order), json!(answer)));
    }
    if let Some(themes) = &case.themes {
        answers.push(("themes".into(), themes.clone(), json!(queue.themes())));
    }
    if let Some(bottleneck) = &case.bottleneck {
        let answer = json!(waits.bottleneck(case.now));
        answers.push(("bottleneck".into(), bottleneck.clone(), answer));
    }
    for (id, times) in &case.times {
        let answer = json!(goal(id).times(case.now));
        answers.push((format!("times of {id}"), times.clone(), answer));
    }
    for (id, usage) in &case.usage {
        let found = goal(id).usage(&usage.answers);
        let expected = json!([usage.complete, usage.steps]);
        let answer = json!([found.complete, found.steps]);
        answers.push((format!("usage of {id}"), expected, answer));
    }
    assert!(!answers.is_empty(), "{}: nothing is asked", case.name);
    answers.retain(|(_, expected, actual)| !same(actual, expected));
    let report = |(what, expected, actual)| {
        let name = &case.name;
        format!("{name}: {what}\nexpected: {expected}\nactual:   {actual}")
    };
    answers.into_iter().map(report).collect()
}

/// `issues.json`: may goals be made from an issue?
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Admission {
    name: String,
    /// The list of people
    people: Vec<String>,
    /// What differs from the issue that the first entry of the file has
    #[serde(default)]
    issue: Map<String, Value>,
    #[serde(flatten)]
    expected: Admitted,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Admitted {
    /// The name of who has accepted it
    Accepted(String),
    /// The name of the author
    Written(String),
    Refuse(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Admissions {
    proposals: Vec<(Map<String, Value>, Option<String>)>,
    issue: Map<String, Value>,
    cases: Vec<Admission>,
}

#[test]
fn issue_data() {
    let text = std::fs::read_to_string(format!("{SPEC}/issues.json")).unwrap();
    let file: Admissions = serde_json::from_str(&text).expect("issues.json");
    assert!(!file.cases.is_empty(), "issues.json has no cases");
    let mut wrong = Vec::new();
    for case in &file.cases {
        let mut issue = file.issue.clone();
        issue.extend(case.issue.clone());
        let issue = serde_json::from_value(issue.into()).expect(&case.name);
        let found = match issues::admit(&issue, &case.people) {
            Ok(issues::Grounds::Accepted(by)) => Admitted::Accepted(by.name.clone()),
            Ok(issues::Grounds::Written(by)) => Admitted::Written(by.name.clone()),
            Err(why) => Admitted::Refuse(why),
        };
        if found != case.expected {
            let (name, expected) = (&case.name, &case.expected);
            wrong.push(format!(
                "{name}\nexpected: {expected:?}\nactual:   {found:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "issues.json:\n{}", wrong.join("\n\n"));
}

/// A tracker that forgets a key must not seem to say something with that.
#[test]
fn an_issue_needs_all_of_its_keys() {
    let text = std::fs::read_to_string(format!("{SPEC}/issues.json")).unwrap();
    let file: Admissions = serde_json::from_str(&text).expect("issues.json");
    let read = |issue: &Map<String, Value>| {
        serde_json::from_value::<issues::Issue>(issue.clone().into()).is_ok()
    };
    let mut more = file.issue.clone();
    more.insert("later".into(), json!(1));
    assert!(read(&more), "a key that only a later version knows");
    for key in file.issue.keys() {
        let mut less = file.issue.clone();
        less.remove(key);
        assert!(!read(&less), "without {key}");
    }
}

/// `cards.json`: what has to be in a card, whether it is still about its goal, and what goes first
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CardData {
    /// What an author writes, with nothing wrong in it
    text: Map<String, Value>,
    /// What pefleet adds
    added: Map<String, Value>,
    login_pages: BTreeMap<String, bool>,
    texts: Vec<CardText>,
    fits: Vec<CardFit>,
    answers: Vec<CardAnswer>,
    ranks: Vec<CardRank>,
    asks: Vec<CardAsks>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CardText {
    name: String,
    #[serde(default)]
    goal: bool,
    /// Where the goal has stopped, if that matters
    stop: Option<cards::Stop>,
    /// What differs from the text at the top. `null` takes a key away.
    text: Map<String, Value>,
    /// How each line of the refusal begins. Without one, the text is taken.
    refuse: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CardFit {
    name: String,
    #[serde(default)]
    card: Map<String, Value>,
    goal: Option<Value>,
    tip: Option<String>,
    files: Option<String>,
    fit: cards::Fit,
    taken_here: Option<bool>,
    /// How the goal of the card has ended, if it has
    #[serde(default)]
    end: Option<cards::End>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CardAnswer {
    name: String,
    #[serde(default)]
    card: Map<String, Value>,
    /// Without what does not matter for it
    answer: Map<String, Value>,
    /// How the refusal begins. Without one, the card can be answered like that.
    #[serde(default)]
    refuse: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CardRank {
    name: String,
    goal: Option<Value>,
    #[serde(default)]
    holds_up: bool,
    #[serde(default)]
    card: Map<String, Value>,
    rank: u8,
}

/// What the worker has said about the gate after its step
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CardAsks {
    name: String,
    goal: Value,
    /// What differs from the card at the top, if a card is there
    card: Option<Map<String, Value>>,
    /// What is there instead of a card
    #[serde(default)]
    kept: Value,
    asks: cards::Asks,
}

#[test]
fn card_data() {
    let text = std::fs::read_to_string(format!("{SPEC}/cards.json")).unwrap();
    let file: CardData = serde_json::from_str(&text).expect("cards.json");
    let with = |base: &Map<String, Value>, more: &Map<String, Value>| {
        let mut all = base.clone();
        all.extend(more.clone());
        all.retain(|_, value| !value.is_null());
        all
    };
    let card = |more: &Map<String, Value>| -> cards::Card {
        let all = with(&with(&file.text, &file.added), more);
        serde_json::from_value(all.into()).expect("a card")
    };
    let queue = |goal: &Value| Queue::from_json(json!({"goals": [goal]})).unwrap();
    let mut wrong = Vec::new();
    for (url, allowed) in &file.login_pages {
        if cards::login::Page::parse(url).is_some() != *allowed {
            wrong.push(format!("unexpected login page decision for {url:?}"));
        }
    }
    for case in &file.texts {
        let written = with(&file.text, &case.text).into();
        let read = cards::Text::read(&written, case.goal);
        let read = read.and_then(|text| match &case.stop {
            Some(stop) => text.may_stand_at(stop),
            None => Ok(()),
        });
        let refused = read.err();
        let refused = refused.unwrap_or_default();
        let lines: Vec<&str> = refused.lines().collect();
        let same = lines.len() == case.refuse.len()
            && lines
                .iter()
                .zip(&case.refuse)
                .all(|(a, b)| a.starts_with(b));
        if !same {
            wrong.push(format!("{}: {lines:#?}", case.name));
        }
    }
    for case in &file.fits {
        let queue = case.goal.as_ref().map(queue);
        let goal = queue.as_ref().map(|queue| &queue.goals()[0]);
        let fit = card(&case.card).fit(goal, case.tip.as_deref(), case.files.as_deref());
        if let Some(expected) = case.taken_here
            && goal.is_some_and(|g| card(&case.card).taken_here(g)) != expected
        {
            wrong.push(format!("{}: unexpected taken stop", case.name));
        }
        if fit != case.fit {
            wrong.push(format!("{}: {fit:?}", case.name));
        }
        let end = card(&case.card).end(goal);
        if end != case.end {
            wrong.push(format!("{}: ended {end:?}", case.name));
        }
    }
    for case in &file.answers {
        let mut all = Map::from_iter([
            ("text".into(), "".into()),
            ("at".into(), 980.into()),
            ("via".into(), "inbox".into()),
        ]);
        all.extend(case.answer.clone());
        let answer = serde_json::from_value(all.into()).expect("an answer");
        let refused = card(&case.card).may_answer(&answer).err();
        let refused = refused.unwrap_or_default();
        if refused.is_empty() != case.refuse.is_empty() || !refused.starts_with(&case.refuse) {
            wrong.push(format!("{}: {refused:?}", case.name));
        }
    }
    for case in &file.ranks {
        let rank = match &case.goal {
            Some(goal) => cards::rank(&queue(goal).goals()[0], case.holds_up),
            None => cards::rank_of_question(&card(&case.card)),
        };
        if rank != case.rank {
            wrong.push(format!("{}: {rank}", case.name));
        }
    }
    for case in &file.asks {
        let written = case.card.as_ref().map(|more| json!(card(more)));
        let kept = written.as_ref().unwrap_or(&case.kept);
        let asks = cards::Asks::of(&queue(&case.goal).goals()[0], kept);
        if asks != case.asks {
            wrong.push(format!("{}: {asks:?}", case.name));
        }
    }
    assert!(wrong.is_empty(), "cards.json:\n{}", wrong.join("\n\n"));
}

/// A view that was started before an update writes cards too.
#[test]
fn a_card_keeps_what_it_does_not_know() {
    let card = json!({"name": "a", "title": "T", "about": "A", "decide": "D", "recommend": "R", "unsure": "U",
        "from": "web", "asked_at": 1, "later": {"b": [1, 2.5]}});
    let read: cards::Card = serde_json::from_value(card).expect("a card");
    let names: Vec<&String> = read.rest.keys().collect();
    assert_eq!(names, ["later"]);
    let written = serde_json::to_value(&read).unwrap();
    assert_eq!(written["later"], json!({"b": [1, 2.5]}));
    assert_eq!(
        serde_json::from_value::<cards::Card>(written).unwrap(),
        read
    );
}

/// Characters are counted and not bytes: a wide one has three.
#[test]
fn a_card_has_room_for_a_text_in_any_language() {
    let text = |title: usize, about: usize| {
        let written = json!({"title": "Ａ".repeat(title), "about": "Ｂ".repeat(about), "decide": "d",
            "recommend": "r", "unsure": "u"});
        cards::Text::read(&written, false).is_ok()
    };
    assert!(text(100, 3897));
    assert!(!text(100, 3898));
    assert!(!text(101, 1));
}

/// Without braces and escapes, for an agent that may not run a command with JSON in it
#[test]
fn a_card_can_be_written_in_lines() {
    let read = |text: &str| cards::from_lines(text);
    let written = "\ntitle: Tags: yes?\nabout: One\n\n  it's \"two\"\ndecide:\nThis\nrecommend: R\nunsure: U\nmore: a.md\n\n- https://b";
    let expected = json!({"title": "Tags: yes?", "about": "One\n\n  it's \"two\"", "decide": "This", "recommend": "R",
        "unsure": "U", "more": ["a.md", "https://b"]});
    assert_eq!(read(written), Some(Ok(expected.clone())));
    assert!(cards::Text::read(&expected, true).is_ok());
    assert_eq!(
        read("options:\n- Old\n- New\nyes: 1"),
        Some(Ok(json!({"options": ["Old", "New"], "yes": 1})))
    );
    assert_eq!(read("{\"title\": 1}"), None);
    assert_eq!(read("Title\ntitle: T"), None);
    let twice = read("title: T\nabout: A\ntitle: again");
    assert_eq!(twice, Some(Err("title is there twice".into())));
}

/// `insights.json`: what a history means
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct History {
    retro: Option<Value>,
    name: String,
    /// What goals have if they do not say it themselves
    #[serde(default)]
    steps: Value,
    lines: Vec<Value>,
    #[serde(default)]
    cards: Vec<CardOf>,
    /// Cards that were closed before this may be missing.
    #[serde(default)]
    cards_since: Option<i64>,
    #[serde(default)]
    looks: Vec<Look>,
    #[serde(default)]
    compares: Vec<Compare>,
    recap: Option<RecapCase>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecapCase {
    from: i64,
    to: i64,
    as_of: i64,
    goals: Vec<Value>,
    answered: Vec<String>,
    expect: Value,
    gap: bool,
}

#[test]
fn recap_data() {
    let text = std::fs::read_to_string(format!("{SPEC}/insights.json")).unwrap();
    let cases: Vec<History> = serde_json::from_str(&text).unwrap();
    for case in cases {
        let Some(test) = &case.recap else { continue };
        let past = Past::read(whole_lines(&case).into_iter());
        let queue = queue_of(&case, &test.goals);
        let period = Period {
            from: test.from,
            to: test.to,
        };
        let found = pefleet_kernel::insights::recap::find(
            &past,
            &queue,
            &Config::default(),
            period,
            pefleet_kernel::follow::Moment {
                wall: test.as_of,
                sample: None,
            },
            &test.answered.iter().map(String::as_str).collect(),
        );
        let rows: Vec<_> = found
            .rows
            .iter()
            .map(|row| {
                json!([
                    row.id,
                    format!("{:?}", row.group),
                    row.last.map(|line| &line.event),
                    row.done
                ])
            })
            .collect();
        assert_eq!(test.expect, json!(rows), "{}", case.name);
        assert_eq!(test.gap, found.gap, "{}", case.name);
    }
}

/// A card in short. `gate` is the step at which its goal waits. Without it, a card about a goal is about a park.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CardOf {
    name: String,
    #[serde(default)]
    question: bool,
    gate: Option<String>,
    since: Option<i64>,
    /// When the step before the gate began, if the card was written there
    after: Option<i64>,
    /// The goal with which a question ends
    with: Option<String>,
    asked: i64,
    /// Each as `[at, taken_at]`
    #[serde(default)]
    answers: Vec<(i64, Option<i64>)>,
    closed: Option<i64>,
}

/// Two periods side by side
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Compare {
    before: [i64; 2],
    after: [i64; 2],
    #[serde(default)]
    config: Config,
    #[serde(default)]
    goals: Vec<Value>,
    #[serde(default)]
    as_of: i64,
    #[serde(default)]
    expect: Value,
    /// Some of the numbers
    #[serde(default)]
    has: Vec<Value>,
    /// What none of the numbers is like
    #[serde(default)]
    lacks: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Look {
    from: i64,
    to: i64,
    #[serde(default)]
    config: Config,
    #[serde(default)]
    goals: Vec<Value>,
    /// When the queue was read. Without it, the history knows everything.
    #[serde(default)]
    as_of: i64,
    #[serde(default)]
    expect: Value,
    /// The causes that are worth a line, and the seconds of all others
    causes: Option<Value>,
}

#[test]
fn retro_data() {
    let text = std::fs::read_to_string(format!("{SPEC}/insights.json")).unwrap();
    let cases: Vec<History> = serde_json::from_str(&text).unwrap();
    use pefleet_kernel::insights::retro::Signal;
    assert!(cases.iter().any(|case| case.retro.is_some()));
    for case in &cases {
        if let Some(expected) = &case.retro {
            let past = Past::read(whole_lines(case).into_iter());
            let findings =
                pefleet_kernel::insights::retro::findings(&past.moves, &queue_of(case, &[]), 0);
            let found = json!(
                findings
                    .iter()
                    .map(|f| {
                        let signal = match f.key.signal {
                            Signal::Fix(_) => "fix",
                            Signal::Reject => "reject",
                            Signal::Park => "park",
                        };
                        json!([signal, f.key.index, f.count])
                    })
                    .collect::<Vec<_>>()
            );
            assert_eq!(&found, expected, "{}", case.name);
        }
    }
}

#[test]
fn insight_data() {
    let text = std::fs::read_to_string(format!("{SPEC}/insights.json")).unwrap();
    let cases: Vec<History> = serde_json::from_str(&text).expect("insights.json");
    assert!(!cases.is_empty(), "insights.json is empty");
    let wrong: Vec<String> = cases.iter().flat_map(wrong_looks).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

fn record_of(case: &History) -> Record {
    let cards = case.cards.iter().map(|card| {
        let why = if card.gate.is_some() { "gate" } else { "park" };
        let stop = json!({"why": why, "gate": card.gate, "since": card.since, "after": card.after});
        let answer = |(at, taken): &(i64, Option<i64>)| json!({"answer": "text", "text": "a", "at": at, "via": "", "taken_at": taken});
        let answers: Vec<Value> = card.answers.iter().map(answer).collect();
        let whole = json!({"name": card.name, "title": "T", "about": "A", "decide": "D", "recommend": "R", "unsure": "U",
            "goal": (!card.question).then_some(&card.name), "stop": if card.question { Value::Null } else { stop },
            "with": card.with, "from": "", "asked_at": card.asked, "answers": answers});
        Kept {
            card: serde_json::from_value(whole).expect(&case.name),
            closed_at: card.closed,
        }
    });
    Record {
        since: case.cards_since,
        pending: Vec::new(),
        cards: cards.collect(),
    }
}

/// The queue as it is now. A goal without steps has those of the case.
fn queue_of(case: &History, goals: &[Value]) -> Queue {
    let mut goals = goals.to_vec();
    for goal in &mut goals {
        let goal = goal.as_object_mut().expect("a goal is an object");
        goal.entry("steps").or_insert_with(|| case.steps.clone());
    }
    Queue::from_json(json!({"goals": goals})).expect(&case.name)
}

#[test]
fn comparison_data() {
    let text = std::fs::read_to_string(format!("{SPEC}/insights.json")).unwrap();
    let cases: Vec<History> = serde_json::from_str(&text).expect("insights.json");
    let wrong: Vec<String> = cases.iter().flat_map(wrong_comparisons).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
    assert!(cases.iter().any(|case| !case.compares.is_empty()));
}

fn wrong_comparisons(case: &History) -> Vec<String> {
    let past = Past::read(whole_lines(case).into_iter());
    let cards = record_of(case);
    let name = &case.name;
    let mut wrong = Vec::new();
    for (i, two) in case.compares.iter().enumerate() {
        let queue = queue_of(case, &two.goals);
        let look = |[from, to]: [i64; 2]| {
            find(
                &past,
                &queue,
                Some(&cards),
                &two.config,
                Period { from, to },
                two.as_of,
            )
        };
        let found = json!(compare(look(two.before), look(two.after)));
        if let Some(path) = differs(&two.expect, &found) {
            wrong.push(format!(
                "insights.json: {name}\ncomparison {i}, at {path}\nexpected: {}\nactual:   {found}",
                two.expect
            ));
        }
        let numbers = found["numbers"].as_array().unwrap();
        for number in &two.has {
            if !numbers.iter().any(|one| differs(number, one).is_none()) {
                let all = &found["numbers"];
                wrong.push(format!(
                    "insights.json: {name}\ncomparison {i} does not have {number}\nactual: {all}"
                ));
            }
        }
        for what in &two.lacks {
            if numbers.iter().any(|one| differs(what, one).is_none()) {
                wrong.push(format!(
                    "insights.json: {name}\ncomparison {i} has a number about {what}"
                ));
            }
        }
    }
    wrong
}

fn wrong_looks(case: &History) -> Vec<String> {
    let past = Past::read(whole_lines(case).into_iter());
    let cards = record_of(case);
    let mut wrong = Vec::new();
    for (i, look) in case.looks.iter().enumerate() {
        let queue = queue_of(case, &look.goals);
        let period = Period {
            from: look.from,
            to: look.to,
        };
        let found = find(
            &past,
            &queue,
            Some(&cards),
            &look.config,
            period,
            look.as_of,
        );
        let mut check = |what: &str, expected: &Value, actual: Value| {
            if let Some(path) = differs(expected, &actual) {
                let name = &case.name;
                wrong.push(format!(
                    "insights.json: {name}\nlook {i}, at {what}{path}\nexpected: {expected}\nactual:   {actual}"
                ));
            }
        };
        check("expect", &look.expect, json!(found));
        if let Some(causes) = &look.causes {
            check("causes", causes, json!(found.causes()));
        }
    }
    wrong
}

/// Where a value differs from the expected one. Keys that are not expected do not count.
fn differs(expected: &Value, actual: &Value) -> Option<String> {
    match (expected, actual) {
        (Value::Null, Value::Object(_)) => None,
        (Value::Object(keys), Value::Object(_)) => keys.iter().find_map(|(key, value)| {
            let found = actual.get(key).unwrap_or(&Value::Null);
            differs(value, found).map(|path| format!(".{key}{path}"))
        }),
        (Value::Array(some), Value::Array(all)) if some.len() == all.len() => {
            let mut pairs = some.iter().zip(all).enumerate();
            pairs.find_map(|(i, (a, b))| differs(a, b).map(|path| format!("[{i}]{path}")))
        }
        _ => (!same(expected, actual)).then(String::new),
    }
}

/// `[at, goal, event, step, state]`, perhaps with an object for other keys, as a line of `history.jsonl`. `was` and
/// `since` are those of the line before about this goal.
fn whole_lines(case: &History) -> Vec<Value> {
    let mut here: BTreeMap<String, (String, i64)> = BTreeMap::new();
    let steps = case.steps.as_array().cloned().unwrap_or_default();
    let mut lines = Vec::new();
    for line in &case.lines {
        let Some(short) = line.as_array() else {
            lines.push(line.clone());
            continue;
        };
        let at = short[0].as_i64().expect("a time");
        let [goal, event, step] = [1, 2, 3].map(|i| short[i].as_str().expect("a text"));
        let index = steps.iter().position(|one| one["name"] == step);
        let index = index.unwrap_or_else(|| panic!("{}: no step {step}", case.name));
        let before = here.get(goal);
        let mut whole = json!({"at": at, "event": event, "goal": goal, "was": before.map(|(was, _)| was),
            "since": before.map(|(_, since)| since), "step": step, "index": index, "of": steps.len(),
            "gate": steps[index]["type"] == "gate", "resources": steps[index].get("resources").unwrap_or(&json!([])),
            "state": short[4], "commit": null, "ready": null});
        if let Some(more) = short.get(5).and_then(Value::as_object) {
            whole.as_object_mut().unwrap().extend(more.clone());
        }
        if event != "fix" {
            match short[4].as_str() {
                Some(state) => here.insert(goal.into(), (format!("{step}/{state}"), at)),
                None => here.remove(goal),
            };
        }
        lines.push(whole);
    }
    lines
}

#[test]
fn problem_data() {
    let text = std::fs::read_to_string(format!("{SPEC}/problems.json")).unwrap();
    let cases: Vec<Unsound> = serde_json::from_str(&text).expect("problems.json");
    assert!(!cases.is_empty(), "problems.json is empty");
    for case in cases {
        let name = &case.name;
        assert_eq!(problems(&case.queue).ok(), case.problems, "{name}");
        if let Some(clashes) = &case.branch_clashes {
            let prefix = Config::default().branch_prefix;
            assert_eq!(&branch_clashes(&case.queue, &prefix), clashes, "{name}");
        }
        if let Some(unknown) = &case.unknown_keys {
            let steps = &case.queue["goals"][0]["steps"];
            assert_eq!(&unknown_keys(steps), unknown, "{name}");
        }
        let queue = Queue::from_json(case.queue);
        let read = queue.and_then(|queue| queue.check_types());
        // A queue with problems may also be unreadable without the case saying so.
        if case.unreadable.is_some() || case.problems.is_some_and(|found| found.is_empty()) {
            assert_eq!(read.err(), case.unreadable, "{name}");
        }
    }
}

fn expand(states: States) -> Vec<Case> {
    let mut cases = Vec::new();
    for case in states.cases {
        for state in &case.states {
            let goal = states
                .goals
                .get(state)
                .unwrap_or_else(|| panic!("no goal is {state}"));
            let mut event = case.event.clone();
            event["goal"] = "a".into();
            cases.push(Case {
                name: format!("{} of a goal that is {state}", event["type"]),
                config: Config::default(),
                now: states.now,
                queue: json!({"goals": [goal]}),
                event,
                expected: case.expected.clone(),
            });
        }
    }
    cases
}

/// The cases in `times.json` and `usage.json` are about the record with that name. All others leave it out.
fn run(case: &Case, file: &str) -> Result<(), String> {
    let queue = Queue::from_json(case.queue.clone())?;
    let mut event = case.event.clone();
    // An event without a stamp is about the present. null stands for a missing one.
    let kind = event["type"].as_str().unwrap_or_default();
    let unstamped = [
        "start",
        "slept",
        "disk",
        "follow",
        "followed",
        "learned",
        "reject",
        "continue",
        "finish",
        "reset",
        "urgent",
        "pause",
        "focus",
        "add",
        "change",
        "adopt",
        "clean",
        "counted",
        "start_check",
        "check_answered",
        "check_over",
        "conditions_answered",
        "ask_person",
    ];
    if event.get("seen").is_none() && !unstamped.contains(&kind) {
        // There is none for an unknown goal, which some events can still be about.
        if let Some(stamp) = queue.stamp(event["goal"].as_str().unwrap()) {
            event["seen"] = serde_json::to_value(stamp).unwrap();
        }
    }
    let event: Event =
        serde_json::from_value(event).map_err(|e| format!("cannot read the event: {e}"))?;
    let expected = &case.expected;
    let decision = match (
        decide(&queue, &event, &case.config, case.now),
        &expected.refuse,
    ) {
        (Ok(decision), None) => decision,
        (Err(refusal), Some(refuse)) => {
            let actual = refusal_json(&refusal, refuse);
            return match same(&actual, refuse) {
                true => Ok(()),
                false => Err(format!("expected: {refuse}\nactual:   {actual}")),
            };
        }
        (Ok(decision), Some(refuse)) => {
            return Err(format!(
                "expected: {refuse}\nactual:   {:?}",
                decision.effects
            ));
        }
        (Err(refusal), None) => return Err(format!("refused: {refusal:?}")),
    };

    let mut after = case.queue.clone();
    let goals = after["goals"].as_array_mut().unwrap();
    goals.retain(|g| !expected.removed.iter().any(|id| g["id"] == **id));
    for (id, change) in &expected.change {
        let goal = goals
            .iter_mut()
            .find(|g| g["id"] == **id)
            .ok_or(format!("there is no goal {id}"))?;
        let goal = goal.as_object_mut().unwrap();
        for key in &change.unset {
            goal.shift_remove(key)
                .ok_or(format!("{key} is not there anyway"))?;
        }
        goal.extend(change.set.clone());
    }
    goals.extend(expected.added.iter().cloned());
    if let Some(order) = &expected.order {
        let place = |goal: &Value| order.iter().position(|id| goal["id"] == **id);
        if goals.len() != order.len() || goals.iter().any(|goal| place(goal).is_none()) {
            return Err(format!("the order has other goals: {order:?}"));
        }
        goals.sort_by_key(place);
    }
    let top = after.as_object_mut().unwrap();
    top.extend(expected.top.clone());
    for key in &expected.top_unset {
        top.shift_remove(key)
            .ok_or(format!("{key} is not there anyway"))?;
    }
    let mut actual = decision.queue.to_json();
    let records = ["times", "usage"];
    for record in records.iter().filter(|r| file != format!("{r}.json")) {
        for goal in actual["goals"].as_array_mut().unwrap() {
            goal.as_object_mut().unwrap().shift_remove(*record);
        }
    }
    if !same(&actual, &after) {
        return Err(format!("expected: {after}\nactual:   {actual}"));
    }
    let effects = serde_json::to_value(&decision.effects).unwrap();
    let wanted = Value::from(expected.effects.clone());
    if !same(&effects, &wanted) {
        return Err(format!("expected: {wanted}\nactual:   {effects}"));
    }
    if let Some(own) = expected.own
        && own != decision.own
    {
        return Err(format!(
            "expected own: {own}\nactual:       {}",
            decision.own
        ));
    }
    if let Some(wanted) = &expected.moves {
        let moves = json!(times::moves(
            &queue,
            &decision.queue,
            &event,
            &case.config,
            case.now,
            &decision.parks
        ));
        if !same(&moves, wanted) {
            return Err(format!("expected moves: {wanted}\nactual:         {moves}"));
        }
    }
    Ok(())
}

/// The text is compared where the case gives one. It has to, unless the kind says everything.
fn refusal_json(refusal: &Refusal, expected: &Value) -> Value {
    let mut actual = match refusal.kind {
        Kind::No | Kind::Problems => json!({"kind": "no", "text": refusal.text}),
        Kind::Damaged => json!({"kind": "damaged", "text": refusal.text}),
        Kind::Wait => json!({"kind": "wait", "text": refusal.text}),
        Kind::Stale => json!({"kind": "stale"}),
        Kind::Need(Need::Check(i)) => json!({"kind": "need", "fact": {"check": i}}),
        Kind::Need(need) => json!({"kind": "need", "fact": format!("{need:?}").to_lowercase()}),
    };
    if refusal.kind == Kind::Stale && expected.get("text").is_some() {
        actual["text"] = refusal.text.clone().into();
    }
    actual
}

const STATES: &[&str] = &[
    "pending",
    "waiting",
    "launching",
    "running",
    "gate",
    "gate+errand",
    "gate+errand, launching",
    "park",
    "done",
    "done+errand",
];
/// The events that are about one goal in the queue
const EVENTS: &[&str] = &[
    "learned",
    "launched",
    "launch_failed",
    "launch_put_off",
    "delivered",
    "not_delivered",
    "recovered",
    "observed",
    "start_check",
    "check_answered",
    "check_over",
    "look",
    "watch_answered",
    "ask_conditions",
    "conditions_answered",
    "ask_person",
    "ask_card",
    "write_card",
    "card_left",
    "ask_worker",
    "put_question",
    "approve",
    "reject",
    "continue",
    "accept",
    "back_to_gate",
    "finish",
    "reset",
    "urgent",
    "pause",
    "change",
    "remove",
    "clean",
    "cleaned",
    "keep",
    "retire",
    "counted",
];

/// What a person can do, and where the check of the goal can be then
const COMMANDS: &[&str] = &[
    "approve",
    "reject",
    "continue",
    "accept",
    "back_to_gate",
    "finish",
    "reset",
    "urgent",
    "pause",
    "change",
    "remove",
    "clean",
    "ask_person",
    "ask_card",
    "ask_worker",
];
const CHECKS: [&str; 4] = [
    "a check that is queued",
    "a check that is running",
    "a check that is later",
    "a check that is cancelled",
];

/// The event of a case, and the states of its goal: the status, and the one of the check if there is one
fn states_of(case: &Case) -> Vec<(String, String)> {
    let queue = Queue::from_json(case.queue.clone()).ok();
    let goal = queue.as_ref().zip(case.event["goal"].as_str());
    let Some(goal) = goal.and_then(|(queue, id)| queue.goal(id)) else {
        return Vec::new();
    };
    let status = goal.get("status").as_str().unwrap_or_default();
    let errand = match goal.has_errand() {
        true if goal.errand_launching() => "+errand, launching",
        true => "+errand",
        false => "",
    };
    let check = goal.check_run().map(|check| match check {
        CheckRun {
            cancelled: true, ..
        } => CHECKS[3],
        CheckRun { phase, .. } => match phase {
            Phase::Queued => CHECKS[0],
            Phase::Running => CHECKS[1],
            Phase::Later => CHECKS[2],
        },
    });
    let event = case.event["type"].as_str().unwrap_or_default();
    let states = std::iter::once(format!("{status}{errand}")).chain(check.map(str::to_string));
    states.map(|state| (event.into(), state)).collect()
}

fn check_coverage(covered: &BTreeSet<(String, String)>) {
    let pairs = |events: &[&'static str], states: &[&'static str]| -> Vec<_> {
        let pair =
            |event: &&'static str| states.iter().map(move |s| (*event, *s)).collect::<Vec<_>>();
        events.iter().flat_map(pair).collect()
    };
    let mut missing = Vec::new();
    for (event, state) in [pairs(EVENTS, STATES), pairs(COMMANDS, &CHECKS)].concat() {
        if !covered.contains(&(event.into(), state.into())) {
            missing.push(format!("{event} of {state}"));
        }
    }
    assert!(missing.is_empty(), "no case for: {}", missing.join(", "));
}

/// `pipelines.json`: a pipeline of a person on top of one that comes with pefleet
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pipelines {
    base: Value,
    cases: Vec<PipelineCase>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PipelineCase {
    name: String,
    file: Value,
    /// For each step of the base that changes: the keys with their new values, `null` for one that is gone
    #[serde(default)]
    steps: Map<String, Value>,
    #[serde(default)]
    parts: Vec<String>,
    #[serde(default)]
    left_out: Vec<String>,
    refused: Option<Vec<String>>,
}

#[test]
fn pipeline_data() {
    use pefleet_kernel::pipelines::{From, compose};
    let text = std::fs::read_to_string(format!("{SPEC}/pipelines.json")).unwrap();
    let file: Pipelines = serde_json::from_str(&text).expect("pipelines.json");
    assert!(!file.cases.is_empty(), "pipelines.json has no cases");
    let mut wrong = Vec::new();
    for case in &file.cases {
        let name = &case.name;
        let composed = compose("quick-trunk", &file.base, &case.file);
        let composed = match (composed, &case.refused) {
            (Err(lines), Some(expected)) => {
                if &lines != expected {
                    wrong.push(format!(
                        "{name}\nexpected: {expected:?}\nactual:   {lines:?}"
                    ));
                }
                continue;
            }
            (Err(lines), None) => {
                wrong.push(format!("{name}: refused: {lines:?}"));
                continue;
            }
            (Ok(_), Some(_)) => {
                wrong.push(format!("{name}: not refused"));
                continue;
            }
            (Ok(composed), None) => composed,
        };
        let parts: Vec<String> = composed
            .parts
            .iter()
            .map(|part| match &part.from {
                From::Base => part.step.clone(),
                From::Changed(said) => format!("{}: {}", part.step, said.join("; ")),
                From::Inserted { after } => format!("{}: after {after}", part.step),
            })
            .collect();
        if parts != case.parts {
            wrong.push(format!(
                "{name}: parts\nexpected: {:?}\nactual:   {parts:?}",
                case.parts
            ));
        }
        if composed.left_out != case.left_out {
            let actual = &composed.left_out;
            wrong.push(format!(
                "{name}: left out\nexpected: {:?}\nactual:   {actual:?}",
                case.left_out
            ));
        }
        let inserted = case.file["insert"].as_array().cloned().unwrap_or_default();
        let expected: Vec<Value> = composed
            .parts
            .iter()
            .map(|part| {
                let of_base = file
                    .base
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|step| step["name"] == part.step.as_str());
                if let Some(step) = of_base.filter(|_| !matches!(part.from, From::Inserted { .. }))
                {
                    let mut step = step.as_object().unwrap().clone();
                    for (key, value) in case
                        .steps
                        .get(&part.step)
                        .and_then(Value::as_object)
                        .into_iter()
                        .flatten()
                    {
                        if value.is_null() {
                            step.shift_remove(key);
                        } else {
                            step.insert(key.clone(), value.clone());
                        }
                    }
                    return Value::Object(step);
                }
                let entry = inserted
                    .iter()
                    .find(|entry| entry["step"]["name"] == part.step.as_str());
                entry.map(|entry| entry["step"].clone()).unwrap_or_default()
            })
            .collect();
        if !same(&composed.steps, &Value::Array(expected.clone())) {
            let actual = &composed.steps;
            wrong.push(format!(
                "{name}: steps\nexpected: {}\nactual:   {actual}",
                Value::Array(expected)
            ));
        }
    }
    assert!(wrong.is_empty(), "pipelines.json:\n{}", wrong.join("\n\n"));
}

#[test]
fn monitor_data() {
    use pefleet_kernel::monitor::{Listener, Notice, State, observe};
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Sample {
        name: String,
        queue: Value,
        before: State,
        listener: Listener,
        #[serde(default)]
        unread: bool,
        now: Time,
        after: State,
        notice: Notice,
    }
    let text = std::fs::read_to_string(format!("{SPEC}/monitor.json")).unwrap();
    let samples: Vec<Sample> = serde_json::from_str(&text).unwrap();
    assert!(!samples.is_empty());
    for sample in samples {
        let queue = Queue::from_json(sample.queue).expect(&sample.name);
        assert_eq!(
            observe(
                &queue,
                sample.before,
                sample.listener,
                sample.now,
                sample.unread
            ),
            (sample.after, sample.notice),
            "{}",
            sample.name
        );
    }
}

#[test]
fn issue_proposals() {
    let text = std::fs::read_to_string(format!("{SPEC}/issues.json")).unwrap();
    let file: Admissions = serde_json::from_str(&text).unwrap();
    for (patch, expected) in file.proposals {
        let mut facts = serde_json::json!({"item":"issue","url":"address","comment_url":"link","id":"comment","author":{"name":"ada","id":"1"},"edited":false,"human":true,"created_at":1,"body":"pefleet propose target approve"});
        facts.as_object_mut().unwrap().extend(patch);
        let comment: issues::Comment = serde_json::from_value(facts).unwrap();
        assert_eq!(
            comment.proposal("issue", "address", "link", "1", "target"),
            expected.as_deref()
        );
    }
}

#[test]
fn bound_wake_data() {
    use pefleet_kernel::monitor::{Wake, WakeDecision};
    let text = std::fs::read_to_string(format!("{SPEC}/wake.json")).unwrap();
    let cases: Vec<(Wake, WakeDecision)> = serde_json::from_str(&text).unwrap();
    assert!(!cases.is_empty());
    for (wake, expected) in cases {
        assert_eq!(wake.decide(), expected, "{wake:?}");
    }
}

#[test]
fn reminder_data() {
    use pefleet_kernel::monitor::Reminder;
    let text = std::fs::read_to_string(format!("{SPEC}/reminder.json")).unwrap();
    let cases: Vec<(Reminder, bool)> = serde_json::from_str(&text).unwrap();
    for (case, expected) in cases {
        assert_eq!(case.due(), expected, "{case:?}");
    }
}
