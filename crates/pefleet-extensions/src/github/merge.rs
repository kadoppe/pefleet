//! For a person: merge one pull request of the goal, at exactly the commit that they have allowed, if `github/mergeable`
//! still says that it may be merged. It deletes no branch, and changes nothing else.
//!
//! Once the merge is asked for, only GitHub's answer about the pull request says whether it is merged: the answer to the
//! merge itself can get lost on its way.

use std::io::{self, Write};

use serde::Deserialize;
use serde_json::Value;

use super::gh::{self, Word};
use super::mergeable::{self, Looked, RETRY_SECS};
use super::request::short;
use crate::answer::{Answer, End};
use crate::json::Object;
use crate::world::{Setting, World};
use crate::{run, state};

const ALLOWED: &str = "PEFLEET_MERGE_ALLOWED";
/// Those of `github/mergeable` count too.
pub const SETTINGS: &[Setting] = &[
    (ALLOWED, ""),
    mergeable::SETTINGS[0],
    mergeable::SETTINGS[1],
    mergeable::SETTINGS[2],
    mergeable::SETTINGS[3],
];
pub const CHANGES: &str = "merges a pull request on GitHub";

/// Never `gh pr merge`: where there is a merge queue, it adds the pull request there, or switches on the automatic merge.
/// GitHub compares the commit itself, so one that was pushed a moment ago is not merged.
const MERGE: &str = "mutation merge($id: ID!, $head: GitObjectID!, $method: PullRequestMergeMethod!) {
  mergePullRequest(input: {pullRequestId: $id, expectedHeadOid: $head, mergeMethod: $method}) { clientMutationId } }";

const MERGED: &str = "query merged($url: URI!) { resource(url: $url) { ... on PullRequest {
    state headRefOid baseRefName mergeCommit { oid } } } }";

const TRIES: u32 = 3;

pub fn run(world: &World) -> Result<Answer, End> {
    let allowed = world.setting(ALLOWED);
    if allowed.is_empty() {
        // Whoever reads the standard error learns why nothing was merged.
        let _ = writeln!(io::stderr(), "This only looks, because {ALLOWED} is empty");
        return mergeable::answer(world, false);
    }
    // Only to look would end with 0 here, and somebody who has named a commit would take that for a merge.
    let Some(allowed) = allowed.to_str().filter(|allowed| is_permission(allowed)) else {
        let why = "nothing was merged, because PEFLEET_MERGE_ALLOWED is not a number, @ and a full commit";
        return Err(person(why.into()));
    };
    let may = match mergeable::look(world)? {
        Looked::Over => return Ok(merged(world, "everything is merged".into())),
        Looked::May(may) => may,
    };
    let (number, commit) = (may.number, &may.commit);
    if may.key() != allowed {
        let (was_number, was) = allowed.split_once('@').unwrap_or_default();
        if number.to_string() != was_number {
            return Err(person(format!(
                "#{number} is next now, and #{was_number} was allowed. If that one is merged, #{number} needs a permission of its own"
            )));
        }
        return Err(person(format!(
            "#{number} is at {} now, and {} was allowed",
            short(commit),
            short(was)
        )));
    }

    world.may_change();
    let fields = [("id", &*may.id), ("head", commit), ("method", may.method)];
    let said = gh::graphql_output(world, &may.url, MERGE, &fields);
    let why = gh::said_why(&said.err).map(String::from);
    // Has GitHub refused it? If the connection broke or GitHub took too long, it can still be at it.
    let refused = is_refusal(&said.out);

    // Whatever came back, only this says whether it is merged.
    let unsure = || {
        End::Later(format!(
            "nobody knows whether #{number} was merged. Ask again"
        ))
    };
    let mut tries = 1;
    let seen = loop {
        let said = gh::graphql_output(world, &may.url, MERGED, &[("url", &may.url)]);
        let seen = read_merged(&said.out).ok_or_else(unsure)?;
        // Unless GitHub has refused, this answer can be older than the merge.
        if &*seen.state != "OPEN" || refused || tries == TRIES {
            break seen;
        }
        tries += 1;
        run::sleep(&world.setting(RETRY_SECS));
    };
    let target = world.target().unwrap_or_default();
    let target = target.to_string_lossy();
    let (head, base) = (&*seen.head_ref_oid, &*seen.base_ref_name);
    match &*seen.state {
        "MERGED" if head != commit => Err(person(format!(
            "#{number} was merged at {}, and {} was allowed. Somebody else may have done that",
            short(head),
            short(commit)
        ))),
        "MERGED" if base != target => Err(person(format!(
            "#{number} was merged into {base} and not into {target}, because somebody has changed that at the same moment"
        ))),
        "MERGED" => {
            let commit = seen.merge_commit.and_then(|commit| commit.0.oid);
            let commit = commit.filter(|commit| !commit.is_empty());
            let commit = commit.map(|commit| format!(" as {commit}"));
            let text = format!(
                "#{number} is merged into {base}{}",
                commit.unwrap_or_default()
            );
            Ok(merged(world, text))
        }
        "OPEN" if refused => {
            let why = why.as_deref().unwrap_or("GitHub gave no reason");
            Err(person(format!("#{number} is still open: {why}")))
        }
        "CLOSED" => Err(person(format!("#{number} was closed without a merge"))),
        _ => Err(unsure()),
    }
}

fn person(text: String) -> End {
    End::Person(text.into_bytes())
}

/// A number, `@` and a full commit, as `github/mergeable` writes it
fn is_permission(text: &str) -> bool {
    let Some((number, commit)) = text.split_once('@') else {
        return false;
    };
    let is_number = number.starts_with(|c: char| ('1'..='9').contains(&c))
        && number.bytes().all(|c| c.is_ascii_digit());
    let is_commit = [40, 64].contains(&commit.len())
        && commit
            .bytes()
            .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
    is_number && is_commit
}

/// It is merged, or nothing was left to merge.
fn merged(world: &World, text: String) -> Answer {
    let mut text = text;
    if state::says_something(world, "after-merge.md").unwrap_or(false) {
        text += "\nafter-merge.md in the directory of the goal says what a person has to do now";
    }
    Answer::Says(text.into_bytes())
}

/// Is this answer to the merge a refusal of GitHub, which has errors and did nothing?
fn is_refusal(out: &[u8]) -> bool {
    let Ok(Value::Object(answer)) = serde_json::from_slice::<Value>(out) else {
        return false;
    };
    let is_nothing = answer
        .get("data")
        .and_then(Value::as_object)
        .and_then(|data| data.get("mergePullRequest"))
        .is_some_and(Value::is_null);
    let has_type = |error: &Value| error.get("type").is_some_and(Value::is_string);
    let errors = answer.get("errors").and_then(Value::as_array);
    let are_errors = errors.is_some_and(|errors| !errors.is_empty() && errors.iter().all(has_type));
    is_nothing && are_errors
}

/// The pull request as GitHub has it now
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Seen {
    state: Word,
    head_ref_oid: Word,
    base_ref_name: Word,
    /// Only the text after the merge needs it.
    #[serde(default)]
    merge_commit: Option<Object<MergeCommit>>,
}

#[derive(Deserialize)]
struct MergeCommit {
    #[serde(default)]
    oid: Option<String>,
}

/// What GitHub says about the pull request after the merge. An answer with errors is none.
fn read_merged(out: &[u8]) -> Option<Seen> {
    let answer: Value = serde_json::from_slice(out).ok()?;
    let answer = answer.as_object()?;
    if !answer.get("errors").unwrap_or(&Value::Null).is_null() {
        return None;
    }
    let seen = answer.get("data")?.get("resource")?.clone();
    Some(serde_json::from_value::<Object<Seen>>(seen).ok()?.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_permission_names_a_number_and_a_full_commit() {
        let (sha1, sha256) = ("0123456789abcdef".repeat(4), "ab".repeat(32));
        let sha1 = &sha1[..40];
        for good in [format!("1@{sha1}"), format!("120@{sha256}")] {
            assert!(is_permission(&good), "{good}");
        }
        for bad in [
            String::new(),
            format!("0@{sha1}"),
            format!("01@{sha1}"),
            format!("1@{}", sha1.to_uppercase()),
            format!("1@{}", &sha1[..39]),
            format!("1@{sha1}0"),
            format!("1@{sha1}\n"),
            format!("1@@{sha1}"),
            format!("+1@{sha1}"),
            format!("1@{sha1}@{sha1}"),
            sha1.to_string(),
        ] {
            assert!(!is_permission(&bad), "{bad}");
        }
    }

    #[test]
    fn only_errors_with_a_type_and_no_merge_are_a_refusal() {
        let refusal = r#"{"data":{"mergePullRequest":null},"errors":[{"type":"UNPROCESSABLE"}]}"#;
        assert!(is_refusal(refusal.as_bytes()));
        for other in [
            "",
            r#"{"data":{"mergePullRequest":{"clientMutationId":null}}}"#,
            r#"{"data":{"mergePullRequest":null},"errors":[]}"#,
            r#"{"data":{"mergePullRequest":null},"errors":[{"type":1}]}"#,
            r#"{"data":{"mergePullRequest":null},"errors":[{"type":"A"},"B"]}"#,
            r#"{"data":{},"errors":[{"type":"A"}]}"#,
            r#"{"data":null,"errors":[{"type":"A"}]}"#,
            &format!("{refusal} {refusal}"),
        ] {
            assert!(!is_refusal(other.as_bytes()), "{other}");
        }
    }

    #[test]
    fn an_answer_with_errors_says_nothing_about_the_merge() {
        let seen = |text: &str| read_merged(text.as_bytes()).map(|seen| seen.state.to_string());
        let merged =
            r#"{"data":{"resource":{"state":"MERGED","headRefOid":"a","baseRefName":"main"}}}"#;
        assert_eq!(seen(merged), Some("MERGED".into()));
        for other in [
            r#"{"data":{"resource":{"state":"MERGED","headRefOid":"a","baseRefName":"main"}},"errors":[]}"#,
            r#"{"data":{"resource":{"state":"","headRefOid":"a","baseRefName":"main"}}}"#,
            r#"{"data":{"resource":{"state":"MERGED","baseRefName":"main"}}}"#,
            r#"{"data":{"resource":{"state":"MERGED","headRefOid":"a","baseRefName":"main","mergeCommit":"x"}}}"#,
            r#"{"data":{"resource":null}}"#,
        ] {
            assert_eq!(seen(other), None, "{other}");
        }
    }
}
