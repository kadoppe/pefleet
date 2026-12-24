//! For a person: merge one pull request of the goal, at exactly the commit that they have allowed, if `github/mergeable`
//! still says that it may be merged. It deletes no branch, and changes nothing else.
//!
//! Once the merge is asked for, only GitHub's answer about the pull request says whether it is merged: the answer to the
//! merge itself can get lost on its way. A pull request in a stack on GitHub takes only the asynchronous merge, which GitHub
//! does in the background. Then this waits until the pull request is merged, or says that it is not yet.

use std::io::{self, Write};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

use super::gh::{self, Word};
use super::mergeable::{self, Looked, May, RETRY_SECS};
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

/// How long it waits for a merge in the background, from its start. pefleet ends it after `PEFLEET_EXTENSION_TIMEOUT_SECS`,
/// 60 by default, and that would count as "ask again" too.
const NO_WAIT_AFTER: Duration = Duration::from_secs(50);
/// And how often it asks at most, so that a short `PEFLEET_GITHUB_RETRY_SECS` does not ask GitHub without end
const TRIES_ASYNC: u32 = 20;

/// Statuses of a merge in the background that is over without a merge, as far as one can guess: only `merged` is known
const FAILED: &[&str] = &["failed", "error", "errored", "canceled", "cancelled"];

/// What GitHub says when only the asynchronous merge takes a pull request
const STACK_REFUSAL: &str = "part of a stack";

/// Send one request. The caller owns all decisions about permission and recovery.
pub(super) fn submit(world: &World, may: &May) -> run::Output {
    let fields = [
        ("id", &*may.id),
        ("head", &*may.commit),
        ("method", may.method),
    ];
    gh::graphql_output(world, &may.url, MERGE, &fields)
}

pub(super) fn submit_async(world: &World, may: &May, path: &str) -> run::Output {
    let method = may.method.to_ascii_lowercase();
    let fields = [
        ("merge_method", &*method),
        ("merge_action", "direct_merge"),
        ("sha", &*may.commit),
    ];
    gh::rest_output(world, &may.url, Some("PUT"), path, &fields)
}

pub fn run(world: &World) -> Result<Answer, End> {
    let start = Instant::now();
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
    let may = match mergeable::look(world) {
        Ok(Looked::Over) => return Ok(merged(world, "everything is merged".into())),
        Ok(Looked::May(may)) if may.key() == allowed => may,
        // A merge in the background may have ended since the last call. Then the next one is another pull request, or
        // cannot be merged yet, and the one that was allowed is merged.
        other => {
            if let Some(text) = was_merged(world, allowed) {
                return Ok(merged(world, text));
            }
            match other? {
                Looked::May(may) => return Err(other_key(&may, allowed)),
                Looked::Over => unreachable!("taken above"),
            }
        }
    };

    world.may_change();
    if may.stacked {
        return merge_in_background(world, &may, start);
    }
    let said = submit(world, &may);
    let why = gh::said_why(&said.err).map(String::from);
    // Has GitHub refused it? If the connection broke or GitHub took too long, it can still be at it.
    let refused = is_refusal(&said.out);

    // Whatever came back, only this says whether it is merged.
    let mut tries = 1;
    let seen = loop {
        let seen = merged_now(world, &may)?;
        // Unless GitHub has refused, this answer can be older than the merge.
        if &*seen.state != "OPEN" || refused || tries == TRIES {
            break seen;
        }
        tries += 1;
        run::sleep(&world.setting(RETRY_SECS));
    };
    // GitHub sees a stack that the question of github/mergeable did not show.
    let is_stack = why
        .as_deref()
        .is_some_and(|why| why.to_ascii_lowercase().contains(STACK_REFUSAL));
    if refused && is_stack && &*seen.state == "OPEN" {
        return merge_in_background(world, &may, start);
    }
    let still = format!("nobody knows whether #{} was merged. Ask again", may.number);
    end(world, &may, seen, refused.then_some(why), still, None)
}

/// The asynchronous merge, which GitHub does in the background, and the wait for it
fn merge_in_background(world: &World, may: &May, start: Instant) -> Result<Answer, End> {
    let number = may.number;
    let Some(repo) = repository(&may.url, number) else {
        return Err(End::Broken(format!(
            "cannot tell the repository from {}",
            may.url
        )));
    };
    let path = format!("repos/{repo}/pulls/{number}/merge-async");
    let said = submit_async(world, may, &path);
    let why = gh::said_why(&said.err).map(String::from);
    // Only a status of GitHub that says that the question was wrong is a refusal. Without one, GitHub can be at it. Too many
    // calls are no refusal either.
    let status = why.as_deref().and_then(gh::http_status);
    let is_refusal = |status: u16| (400..500).contains(&status) && status != 429;
    let refused = !said.succeeded() && status.is_some_and(is_refusal);
    let uuid = match refused {
        true => None,
        false => read_word(&said.out, "uuid"),
    };

    let mut last = None;
    let mut tries = 1;
    let is_over = |tries: u32| tries >= TRIES_ASYNC || start.elapsed() >= NO_WAIT_AFTER;
    let seen = loop {
        if let Some(uuid) = &uuid {
            let said = gh::rest_output(world, &may.url, None, &format!("{path}/{uuid}"), &[]);
            last = read_word(&said.out, "status").or(last);
        }
        // What the merge in the background says is shown, and never trusted alone: only the pull request decides. Even after
        // a refusal it is asked until the end: a merge that an earlier call has asked for can still be running.
        let seen = merged_now(world, may)?;
        let has_failed = last
            .as_deref()
            .is_some_and(|status| FAILED.contains(&status));
        if &*seen.state != "OPEN" || has_failed || is_over(tries) {
            break seen;
        }
        tries += 1;
        run::sleep(&world.setting(RETRY_SECS));
    };
    let status = last.as_deref().unwrap_or("unknown");
    let still = format!(
        "GitHub is still merging #{number} in the background (status: {status}). Ask again with the same permission"
    );
    let next = |world: &World| next_moved(world, may, &is_over, tries);
    let refused = match FAILED.contains(&status) {
        true => Some(Some(format!(
            "GitHub's merge in the background says {status}"
        ))),
        false => refused.then_some(why),
    };
    end(
        world,
        may,
        seen,
        refused,
        still,
        Some(&next as &dyn Fn(&World) -> String),
    )
}

/// What became of the pull request. `refused`: GitHub has refused the merge, with its reason if it gave one. `still`: what
/// to say if it is open and nobody knows why. `next`: what to say after a merge about the pull request above it
fn end(
    world: &World,
    may: &May,
    seen: Seen,
    refused: Option<Option<String>>,
    still: String,
    next: Option<&dyn Fn(&World) -> String>,
) -> Result<Answer, End> {
    let number = may.number;
    let commit = &may.commit;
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
            let mut text = merged_text(number, &seen);
            if let Some(next) = next {
                text += &next(world);
            }
            Ok(merged(world, text))
        }
        "OPEN" => match refused {
            Some(why) => {
                let why = why.as_deref().unwrap_or("GitHub gave no reason");
                Err(person(format!("#{number} is still open: {why}")))
            }
            None => Err(End::Later(still)),
        },
        "CLOSED" => Err(person(format!("#{number} was closed without a merge"))),
        _ => Err(End::Later(still)),
    }
}

fn merged_text(number: u64, seen: &Seen) -> String {
    let commit = seen
        .merge_commit
        .as_ref()
        .and_then(|commit| commit.0.oid.as_deref());
    let commit = commit.filter(|commit| !commit.is_empty());
    let commit = commit.map(|commit| format!(" as {commit}"));
    format!(
        "#{number} is merged into {}{}",
        seen.base_ref_name,
        commit.unwrap_or_default()
    )
}

/// The pull request as GitHub has it now
fn merged_now(world: &World, may: &May) -> Result<Seen, End> {
    let said = gh::graphql_output(world, &may.url, MERGED, &[("url", &may.url)]);
    read_merged(&said.out).ok_or_else(|| {
        End::Later(format!(
            "nobody knows whether #{} was merged. Ask again",
            may.number
        ))
    })
}

/// Why the permission does not fit the pull request that is next
fn other_key(may: &May, allowed: &str) -> End {
    let (number, commit) = (may.number, &may.commit);
    let (was_number, was) = allowed.split_once('@').unwrap_or_default();
    if number.to_string() != was_number {
        return person(format!(
            "#{number} is next now, and #{was_number} was allowed. If that one is merged, #{number} needs a permission of its own"
        ));
    }
    person(format!(
        "#{number} is at {} now, and {} was allowed",
        short(commit),
        short(was)
    ))
}

/// Is the pull request that was allowed merged already, at the commit that was allowed and into the target? Then what to
/// say. Whatever cannot be told is no.
fn was_merged(world: &World, allowed: &str) -> Option<String> {
    let (number, commit) = allowed.split_once('@')?;
    let all = state::pull_requests(world).ok()??;
    let one = all
        .iter()
        .find(|one| one.url.ends_with(&format!("/pull/{number}")))?;
    let said = gh::graphql_output(world, &one.url, MERGED, &[("url", &one.url)]);
    let seen = read_merged(&said.out)?;
    let target = world.target()?;
    let is = &*seen.state == "MERGED"
        && &*seen.head_ref_oid == commit
        && *seen.base_ref_name == *target.to_string_lossy();
    if !is {
        return None;
    }
    Some(merged_text(number.parse().ok()?, &seen))
}

/// After a merge in a stack, GitHub moves the base of the pull request above it to the target. Has it done so yet? Only
/// for the text: nothing else depends on it.
fn next_moved(world: &World, may: &May, is_over: &dyn Fn(u32) -> bool, tries: u32) -> String {
    let Some(all) = state::pull_requests(world).ok().flatten() else {
        return String::new();
    };
    let Some(at) = all.iter().position(|one| one.url == may.url) else {
        return String::new();
    };
    let Some(next) = all.get(at + 1) else {
        return String::new();
    };
    let number = next.url.rsplit('/').next().unwrap_or_default();
    let target = world.target().unwrap_or_default();
    let target = target.to_string_lossy();
    let mut tries = tries;
    loop {
        let said = gh::graphql_output(world, &next.url, MERGED, &[("url", &next.url)]);
        match read_merged(&said.out) {
            Some(seen) if &*seen.state != "OPEN" => return String::new(),
            Some(seen) if *seen.base_ref_name == *target => {
                return format!("\n#{number} goes into {target} now.");
            }
            _ if is_over(tries) => {
                return format!(
                    "\nGitHub has not said yet that #{number} goes into {target}. Look again in a minute."
                );
            }
            _ => {}
        }
        tries += 1;
        run::sleep(&world.setting(RETRY_SECS));
    }
}

/// `OWNER/REPOSITORY` from the address of the pull request with this number
pub(super) fn repository(url: &str, number: u64) -> Option<String> {
    let (_, rest) = url.split_once("://")?;
    let parts: Vec<&str> = rest.split('/').collect();
    let is = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    };
    match parts[..] {
        [_, owner, name, "pull", n] if is(owner) && is(name) && n == number.to_string() => {
            Some(format!("{owner}/{name}"))
        }
        _ => None,
    }
}

/// A word in an answer of the REST API: letters, digits, `-` and `_`, since it can go into a path or a text
pub(super) fn read_word(out: &[u8], key: &str) -> Option<String> {
    let answer: Value = serde_json::from_slice(out).ok()?;
    let word = answer.get(key)?.as_str()?;
    let is_word = !word.is_empty()
        && word.len() <= 64
        && word
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_');
    is_word.then(|| word.to_string())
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
