//! Who has the next move in a pull request of somebody else that a goal reviews: the person, once the review is ready, the
//! author, once the person has written there since the goal came to its gate, and the person again once the author has
//! answered. Only the person who asks GitHub and the author count, and nothing that anybody has written gets into a text.

use serde::Deserialize;
use serde_json::Value;

use super::{Login, Move, Next, Said, moved, unread};
use crate::github::gh::State;
use crate::json::{Object, given};
use crate::time;

/// GitHub can leave thread replies out of the timeline, but lists them as reviews.
const FIELDS: &str = "fragment answered on PullRequest { number state isDraft author { login }
  commits(last: 1) { nodes { commit { committedDate author { user { login } } } } }
  reviews(last: 50) { nodes { __typename state submittedAt author { login } } }
  timelineItems(last: 50, itemTypes: [ISSUE_COMMENT, PULL_REQUEST_REVIEW]) { nodes { __typename
    ... on IssueComment { createdAt author { login } }
    ... on PullRequestReview { state submittedAt author { login } } } } }";

/// A goal that reviews a pull request of somebody else
pub struct Asked {
    pub url: String,
    /// Since when the goal is at its gate, in seconds
    pub since: i64,
}

/// A pull request as GitHub has described it, with the login that has asked
pub struct Described {
    url: String,
    viewer: String,
    pull: Pull,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    number: u64,
    is_draft: bool,
    state: State,
    /// Nobody if the account is gone
    #[serde(deserialize_with = "given")]
    author: Option<Object<Login>>,
    commits: Object<Commits>,
    reviews: Object<Items>,
    timeline_items: Object<Items>,
}

#[derive(Deserialize)]
struct Commits {
    nodes: Vec<Option<Object<Node>>>,
}

#[derive(Deserialize)]
struct Node {
    #[serde(deserialize_with = "given")]
    commit: Option<Object<Commit>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Commit {
    committed_date: String,
    /// Nobody if git names no account of GitHub
    #[serde(deserialize_with = "given")]
    author: Option<Object<CommitAuthor>>,
}

#[derive(Deserialize)]
struct CommitAuthor {
    #[serde(deserialize_with = "given")]
    user: Option<Object<Login>>,
}

#[derive(Deserialize)]
struct Items {
    nodes: Vec<Option<Item>>,
}

#[derive(Deserialize)]
#[serde(tag = "__typename")]
enum Item {
    IssueComment {
        #[serde(rename = "createdAt")]
        created_at: String,
        #[serde(deserialize_with = "given")]
        author: Option<Object<Login>>,
    },
    PullRequestReview {
        state: String,
        #[serde(rename = "submittedAt", deserialize_with = "given")]
        submitted_at: Option<String>,
        #[serde(deserialize_with = "given")]
        author: Option<Object<Login>>,
    },
}

/// The arguments of gh for one query, with an alias for each pull request
pub fn query(host: &str, urls: &[&str]) -> Vec<String> {
    let (mut variables, mut aliases) = (String::new(), String::new());
    let mut values = Vec::new();
    for (n, url) in urls.iter().enumerate() {
        variables += &format!(" $u{n}: URI!");
        aliases += &format!(" p{n}: resource(url: $u{n}) {{ ...answered }}");
        values.extend(["-f".to_string(), format!("u{n}={url}")]);
    }
    let query =
        format!("query=query answered({variables}) {{ viewer {{ login }}{aliases} }} {FIELDS}");
    let call = ["api", "graphql", "--hostname", host, "-f", &query].map(String::from);
    call.into_iter().chain(values).collect()
}

/// The pull requests in an answer that can be read. `None` if the answer is not what a query gets.
pub fn pulls_in(answer: &Value, urls: &[&str]) -> Option<Vec<Described>> {
    let unread = unread(answer.get("errors"))?;
    let data = answer.get("data")?.as_object()?;
    let viewer = data.get("viewer").and_then(|viewer| viewer.get("login"));
    let viewer = viewer.and_then(Value::as_str).unwrap_or_default();
    if viewer.is_empty()
        || unread
            .iter()
            .any(|place| place.as_ref().is_none_or(|place| place == "viewer"))
    {
        return Some(vec![]);
    }
    let pulls = urls.iter().enumerate().filter_map(|(n, url)| {
        let alias = format!("p{n}");
        let is_bad = |place: &Option<Value>| place.as_ref().is_none_or(|place| *place == *alias);
        if unread.iter().any(is_bad) {
            return None;
        }
        let pull = serde_json::from_value::<Object<Pull>>(data.get(&alias)?.clone()).ok()?;
        if url.rsplit('/').next()?.parse::<u64>().ok()? != pull.0.number {
            return None;
        }
        Some(Described {
            url: url.to_string(),
            viewer: viewer.into(),
            pull: pull.0,
        })
    });
    Some(pulls.collect())
}

/// Who has the next move in the pull request that a goal reviews. `Err` says why it is left out.
pub fn answer(goal: &str, asked: &Asked, described: &[Described]) -> Result<Said, String> {
    let Some(one) = described.iter().find(|one| one.url == asked.url) else {
        return Err(format!("because {} cannot be read", asked.url));
    };
    let judged = judged(asked.since, &one.viewer, &one.pull)?;
    Ok(Said {
        goal: goal.into(),
        next: Some(judged.next.word()),
        text: judged.text,
        url: Some(asked.url.clone()),
        news: judged.news.into_iter().collect(),
        commit: None,
    })
}

/// A time as GitHub writes it, with its seconds
struct When<'a> {
    text: &'a str,
    seconds: i64,
}

fn when(text: &str) -> Result<When<'_>, String> {
    let seconds =
        time::seconds(text).ok_or("because GitHub has written a time that cannot be read")?;
    Ok(When { text, seconds })
}

/// The first condition that fits decides. `over` is never said, so no gate opens by itself.
fn judged(since: i64, viewer: &str, pull: &Pull) -> Result<Move, String> {
    let number = pull.number;
    match pull.state {
        State::Merged => {
            let text = format!("#{number} was merged; approving ends the review");
            return Ok(moved(Next::You, format!("merged:{number}"), text));
        }
        State::Closed => {
            let text = format!("#{number} was closed without a merge; approving ends the review");
            return Ok(moved(Next::You, format!("closed:{number}"), text));
        }
        State::Open => {}
    }
    let is = |login: &str, who: &str| login.eq_ignore_ascii_case(who);
    let Some(author) = pull.author.as_ref().map(|author| &*author.login) else {
        return Ok(moved(
            Next::You,
            None,
            format!("#{number} has no author any more"),
        ));
    };
    if is(author, viewer) {
        return Ok(moved(
            Next::You,
            None,
            format!("#{number} is your own pull request"),
        ));
    }

    if pull.is_draft {
        return Ok(moved(Next::Others, None, format!("#{number} is a draft")));
    }
    activity(since, viewer, pull, author)
}

fn activity(since: i64, viewer: &str, pull: &Pull, author: &str) -> Result<Move, String> {
    let number = pull.number;
    let is = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    // A truncated timeline can omit an author's reply.
    if pull.timeline_items.nodes.len() >= 50 || pull.reviews.nodes.len() >= 50 {
        return Err("because the review history may be incomplete".into());
    }
    // Who has written when. A review that is not submitted is seen by nobody else.
    let mut items = Vec::new();
    // A review in both lists counts just once when we take the latest time below.
    for item in pull.timeline_items.nodes.iter().chain(&pull.reviews.nodes) {
        let item = item
            .as_ref()
            .ok_or("because GitHub could not give all of its timeline or reviews")?;
        let (login, at) = match item {
            Item::IssueComment { created_at, author } => (author, created_at.as_str()),
            Item::PullRequestReview {
                state,
                submitted_at,
                author,
            } => match submitted_at {
                Some(at) if state != "PENDING" => (author, at.as_str()),
                _ => continue,
            },
        };
        let Some(login) = login.as_ref().map(|login| &*login.login) else {
            continue;
        };
        items.push((login, when(at)?));
    }
    let latest = |who: &str, after: i64| {
        let mine = items
            .iter()
            .filter(|(login, at)| is(login, who) && at.seconds > after);
        mine.map(|(_, at)| at).max_by_key(|at| at.seconds)
    };
    let Some(asked) = latest(viewer, since) else {
        let text =
            format!("the review of #{number} is ready, and you have not written there since");
        return Ok(moved(Next::You, None, text));
    };
    let commit = match &pull.commits.nodes[..] {
        [] => None,
        [Some(node)] => {
            let commit = node
                .commit
                .as_ref()
                .ok_or("because GitHub could not give its newest commit")?;
            // Only one of the author: GitHub makes the commit of "Update branch" in the name of who presses it, and a bot or
            // somebody else who pushes is no answer.
            let by = commit
                .author
                .as_ref()
                .and_then(|author| author.user.as_ref());
            let by_author = by.is_some_and(|user| is(&user.login, author));
            let at = when(&commit.committed_date)?;
            by_author.then_some(at)
        }
        _ => return Err("because GitHub could not give its newest commit".into()),
    };
    let commit = commit.filter(|commit| commit.seconds > asked.seconds);
    let answered = [latest(author, asked.seconds), commit.as_ref()];
    let answered = answered.into_iter().flatten().max_by_key(|at| at.seconds);
    let Some(answered) = answered else {
        let text = format!("#{number} waits for {author} to answer what you wrote");
        return Ok(moved(Next::Others, None, text));
    };
    Ok(moved(
        Next::You,
        format!("answered:{number}@{}", answered.text),
        format!("{author} has answered on #{number} since you wrote"),
    ))
}

/// Only facts about a PR. No commit here can be used to approve a gate.
pub(super) fn facts(url: &str, described: &[Described]) -> Option<Value> {
    let one = described.iter().find(|one| one.url == url)?;
    let pull = &one.pull;
    let state = match pull.state {
        State::Open => "open",
        State::Merged => "merged",
        State::Closed => "closed",
    };
    let answered = pull.author.as_ref().and_then(|a| {
        if a.login.eq_ignore_ascii_case(&one.viewer) {
            return None;
        }
        let seen = activity(0, &one.viewer, pull, &a.login).ok()?;
        match seen.next {
            Next::Others => Some(false),
            Next::You if seen.news.is_some() => Some(true),
            _ => None,
        }
    });
    Some(serde_json::json!({"url":url,"state":state,"draft":pull.is_draft,"answered":answered}))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// 2026-12-14T10:00:00Z
    const SINCE: i64 = 1_797_242_400;

    fn comment(who: &str, at: &str) -> Value {
        json!({"__typename": "IssueComment", "createdAt": at, "author": {"login": who}})
    }

    fn review(who: &str, state: &str, at: Option<&str>) -> Value {
        json!({"__typename": "PullRequestReview", "state": state, "submittedAt": at, "author": {"login": who}})
    }

    fn pull(state: &str, items: &[Value], committed: Option<&str>) -> Pull {
        let commits = match committed {
            Some(at) => {
                json!([{"commit": {"committedDate": at, "author": {"user": {"login": "bob"}}}}])
            }
            None => json!([]),
        };
        let value = json!({"number": 7, "isDraft":false,"state": state, "author": {"login": "bob"},
            "commits": {"nodes": commits}, "timelineItems": {"nodes": items}, "reviews": {"nodes": []}});
        serde_json::from_value::<Object<Pull>>(value)
            .expect("a pull request")
            .0
    }

    fn says(pull: &Pull) -> (&'static str, Option<String>, String) {
        let judged = judged(SINCE, "Ada", pull).expect("an answer");
        (judged.next.word(), judged.news, judged.text)
    }

    const BEFORE: &str = "2026-12-14T09:00:00Z";

    #[test]
    fn before_the_person_has_written_since_the_gate_the_move_is_theirs() {
        let quiet = pull(
            "OPEN",
            &[
                comment("ada", BEFORE),
                comment("bob", "2026-12-14T11:00:00Z"),
            ],
            None,
        );
        let text = "the review of #7 is ready, and you have not written there since";
        assert_eq!(says(&quiet), ("you", None, text.into()));
        // A review that is only pending is seen by nobody else.
        let pending = pull(
            "OPEN",
            &[
                review("ada", "PENDING", None),
                review("ada", "COMMENTED", None),
            ],
            None,
        );
        assert_eq!(says(&pending).0, "you");
    }

    #[test]
    fn after_the_person_has_written_the_author_has_the_move() {
        let written = [comment("ADA", "2026-12-14T10:30:00Z")];
        let waits = (
            "others",
            None,
            "#7 waits for bob to answer what you wrote".to_string(),
        );
        assert_eq!(says(&pull("OPEN", &written, Some(BEFORE))), waits);
        let reviewed = [review(
            "ada",
            "CHANGES_REQUESTED",
            Some("2026-12-14T10:30:00Z"),
        )];
        assert_eq!(says(&pull("OPEN", &reviewed, None)).0, "others");
        // Somebody else, or the author before the person, is no answer.
        let others = [
            comment("bob", "2026-12-14T10:10:00Z"),
            written[0].clone(),
            comment("eve", "2026-12-14T11:00:00Z"),
        ];
        assert_eq!(says(&pull("OPEN", &others, None)).0, "others");
    }

    #[test]
    fn an_answer_of_the_author_or_a_new_commit_gives_the_move_back_with_news() {
        let written = comment("ada", "2026-12-14T10:30:00Z");
        let answered = [
            written.clone(),
            review("bob", "COMMENTED", Some("2026-12-14T11:00:00Z")),
        ];
        let back = (
            "you",
            Some("answered:7@2026-12-14T11:00:00Z".to_string()),
            "bob has answered on #7 since you wrote".to_string(),
        );
        assert_eq!(says(&pull("OPEN", &answered, None)), back);
        let pushed = says(&pull(
            "OPEN",
            std::slice::from_ref(&written),
            Some("2026-12-14T10:45:00Z"),
        ));
        assert_eq!(pushed.1.as_deref(), Some("answered:7@2026-12-14T10:45:00Z"));
        // Of both, the later one names it.
        let both = says(&pull("OPEN", &answered, Some("2026-12-14T12:00:00Z")));
        assert_eq!(both.1.as_deref(), Some("answered:7@2026-12-14T12:00:00Z"));
        // The person writes again, and waits again.
        let again = [
            answered[0].clone(),
            answered[1].clone(),
            comment("ada", "2026-12-14T11:30:00Z"),
        ];
        assert_eq!(says(&pull("OPEN", &again, None)).0, "others");
    }

    #[test]
    fn a_pull_request_that_is_over_or_has_no_other_author_is_the_move_of_the_person() {
        let merged = says(&pull("MERGED", &[], None));
        assert_eq!((merged.0, merged.1.as_deref()), ("you", Some("merged:7")));
        let closed = says(&pull("CLOSED", &[], None));
        assert_eq!((closed.0, closed.1.as_deref()), ("you", Some("closed:7")));
        let own = judged(
            SINCE,
            "BOB",
            &pull("OPEN", &[comment("bob", "2026-12-14T10:30:00Z")], None),
        );
        assert_eq!(own.expect("an answer").text, "#7 is your own pull request");
    }

    #[test]
    fn a_commit_of_somebody_else_is_no_answer() {
        for by in [
            json!({"user": {"login": "ada"}}),
            json!({"user": {"login": "renovate"}}),
            json!({"user": null}),
            json!(null),
        ] {
            let commit =
                json!([{"commit": {"committedDate": "2026-12-14T10:45:00Z", "author": by}}]);
            let value = json!({"number": 7,"isDraft":false, "state": "OPEN", "author": {"login": "bob"}, "commits": {"nodes": commit},
                "timelineItems": {"nodes": [comment("ada", "2026-12-14T10:30:00Z")]}, "reviews": {"nodes": []}});
            let pushed = serde_json::from_value::<Object<Pull>>(value)
                .expect("a pull request")
                .0;
            assert_eq!(says(&pushed).0, "others", "{by}");
        }
    }

    #[test]
    fn an_answer_with_errors_counts_without_what_they_name() {
        let pull = json!({"number": 7,"isDraft":false, "state": "MERGED", "author": null, "commits": {"nodes": []},
            "timelineItems": {"nodes": []}, "reviews": {"nodes": []}});
        let urls = ["https://h/o/r/pull/7", "https://h/o/r/pull/8"];
        let answer = |errors: Value| {
            let mut other = pull.clone();
            other["number"] = json!(8);
            let answer = json!({"data": {"viewer": {"login": "ada"}, "p0": pull, "p1": other}, "errors": errors});
            let pulls = pulls_in(&answer, &urls).expect("an answer");
            pulls.into_iter().map(|one| one.url).collect::<Vec<_>>()
        };
        assert_eq!(answer(json!(null)), urls);
        assert_eq!(answer(json!([{"path": ["p1", "author"]}])), [urls[0]]);
        assert!(answer(json!([{"path": ["viewer"]}])).is_empty());
        assert!(answer(json!([{"message": "somewhere"}])).is_empty());
        let without_viewer = json!({"data": {"viewer": null, "p0": pull}});
        assert!(
            pulls_in(&without_viewer, &urls[..1])
                .expect("an answer")
                .is_empty()
        );
    }

    #[test]
    fn what_cannot_be_read_leaves_the_goal_out() {
        let odd = pull("OPEN", &[comment("ada", "yesterday")], None);
        assert!(judged(SINCE, "ada", &odd).is_err());
        let mut gap = pull("OPEN", &[comment("ada", "2026-12-14T10:30:00Z")], None);
        gap.timeline_items.0.nodes.push(None);
        assert!(judged(SINCE, "ada", &gap).is_err());
    }
}
