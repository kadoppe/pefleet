//! Watcher: does an open pull request of the goal conflict with its base?

use serde::Deserialize;

use super::gh::{self, Word};
use super::request::{leave_alone, numbered, short};
use crate::answer::{Answer, End};
use crate::json::Object;
use crate::world::{Setting, World};
use crate::{run, state};

const RETRY_SECS: &str = "PEFLEET_GITHUB_RETRY_SECS";
pub const SETTINGS: &[Setting] = &[(RETRY_SECS, "2")];

/// pefleet would cut off the end of a longer request without a word, and the worker would miss branches.
const LONGEST: usize = 3800;

/// The baseRefOid of a pull request can be older than the commit at its base. The target of baseRef is not.
const QUERY: &str = "query($url: URI!) { resource(url: $url) { ... on PullRequest {
  number state additions deletions mergeable headRefOid baseRefName baseRef { target { oid } } } } }";

/// What GitHub says about a pull request
#[derive(Debug, Deserialize, PartialEq)]
struct Pull {
    number: u64,
    #[serde(flatten)]
    diff: super::stack::Diff,
    #[serde(flatten)]
    state: State,
}

/// What is asked of a pull request depends on its state: the base of one that is over can be gone, for example. `serde`
/// would also take the number of a variant for its name here, which GitHub never sends.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(
    tag = "state",
    rename_all = "SCREAMING_SNAKE_CASE",
    rename_all_fields = "camelCase"
)]
enum State {
    Open {
        mergeable: Merge,
        head_ref_oid: Word,
        base_ref_name: Word,
        base_ref: Object<Base>,
    },
    Closed {
        base_ref_name: Word,
    },
    Merged,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Merge {
    Mergeable,
    Conflicting,
    /// GitHub computes the answer only when it is asked.
    Unknown,
}

#[derive(Debug, Deserialize, PartialEq)]
struct Base {
    target: Object<Target>,
}

#[derive(Debug, Deserialize, PartialEq)]
struct Target {
    oid: Word,
}

/// A pull request of the goal, with what GitHub says about it now. One that was merged stays merged, so nobody asks about
/// it: `None`.
struct Live {
    url: String,
    branch: String,
    pull: Option<Pull>,
}

pub fn run(world: &World) -> Result<Answer, End> {
    let Some(known) = state::pull_requests(world)? else {
        return Ok(Answer::Fine);
    };
    let mut tries = 1;
    let live = loop {
        let live = ask(world, &known)?;
        if let Some(warning) = stack_warning(&live, &known) {
            return Err(End::Person(warning.into_bytes()));
        }
        let Some(unknown) = live.iter().find(|one| one.is(&Merge::Unknown)) else {
            break live;
        };
        if tries == 3 {
            let url = &unknown.url;
            return Err(End::Later(format!(
                "GitHub is still computing whether {url} can be merged"
            )));
        }
        tries += 1;
        run::sleep(&world.setting(RETRY_SECS));
    };
    if !live.iter().any(|one| one.is(&Merge::Conflicting)) {
        return Ok(Answer::Fine);
    }
    let split = state::Split::of(world)?;
    let segments = split.is_there().then(|| split.path());
    let request = request(&live, &world.branch()?, segments.as_deref());
    if request.chars().count() > LONGEST {
        let why = "Pull requests conflict with their base, but there are too many for one request";
        return Err(End::Person(why.into()));
    }
    Ok(Answer::Fix(request))
}

/// Check before sending any errand. Merging an obsolete base into a branch cannot fix the stack.
fn stack_warning(live: &[Live], known: &[Object<state::PullRequest>]) -> Option<String> {
    for (i, one) in live.iter().enumerate() {
        let Some(Pull {
            number,
            diff,
            state: State::Open { base_ref_name, .. },
            ..
        }) = &one.pull
        else {
            continue;
        };
        let mut merged = live[..i].iter().filter(|lower| {
            matches!(lower.state(), State::Merged)
                && lower.url.rsplit_once("/pull/").map(|(repo, _)| repo)
                    == one.url.rsplit_once("/pull/").map(|(repo, _)| repo)
        });
        if merged.clone().any(|lower| lower.branch == **base_ref_name) {
            return Some(format!(
                "#{number} still targets a merged branch. Check its base before merging"
            ));
        }
        if merged.next().is_some()
            && let Some(text) = diff.warning(*number, known[i].diff_lines)
        {
            return Some(text);
        }
    }
    None
}

fn ask(world: &World, known: &[Object<state::PullRequest>]) -> Result<Vec<Live>, End> {
    let ask = |one: &Object<state::PullRequest>| {
        let pull = match one.state.as_str() {
            "MERGED" => None,
            _ => Some(gh::ask(world, &one.url, QUERY)?),
        };
        Ok(Live {
            url: one.url.clone(),
            branch: one.branch.clone(),
            pull,
        })
    };
    known.iter().map(ask).collect()
}

impl Live {
    /// Is it open, and is this what GitHub says about a merge?
    fn is(&self, what: &Merge) -> bool {
        matches!(self.state(), State::Open { mergeable, .. } if mergeable == what)
    }

    fn state(&self) -> &State {
        self.pull
            .as_ref()
            .map_or(&State::Merged, |pull| &pull.state)
    }
}

/// The errand, with its key in the first line. An agent reads this, so nothing that strangers can write may be in it.
fn request(live: &[Live], goal: &str, segments: Option<&str>) -> String {
    // The list starts at the first open pull request: merging into a closed one below it would only add changes that nobody
    // reviews there.
    let is_open = |one: &&Live| matches!(one.state(), State::Open { .. });
    let above = live.iter().skip_while(|one| !is_open(one));

    let (mut branches, mut last) = (Vec::new(), "");
    for one in above {
        let (base, closed) = match one.state() {
            State::Open { base_ref_name, .. } => (base_ref_name, ""),
            State::Closed { base_ref_name } => (base_ref_name, ", closed"),
            State::Merged => continue,
        };
        let Live { url, branch, .. } = one;
        branches.push(format!("- {branch}, merge {base} into it ({url}{closed})"));
        last = branch;
    }

    let (mut keys, mut conflicts) = (Vec::new(), Vec::new());
    for one in live {
        if let Some(Pull { number, state, .. }) = &one.pull
            && let State::Open {
                mergeable: Merge::Conflicting,
                head_ref_oid,
                base_ref,
                ..
            } = state
        {
            let (head, base) = (short(head_ref_oid), short(&base_ref.target.oid));
            keys.push(format!("{number}@{head}+{base}"));
            conflicts.push(format!("{} conflicts with its base.", one.url));
        }
    }

    let mut steps = vec![
        "Fetch. If somebody else pushed to one of the branches below, bring your local branch up to date first.".into(),
        "Go through the branches below in this order, and merge into each the base named after it. If the base is in the list too, use your local branch with the merges you just made. Otherwise use the version from the remote. Never rebase, and never force a push.".into(),
        "Keep the changes of the base, and fit the work of this goal to them. If a conflict needs a decision about how the software should behave, abort the merge, push nothing, and ask for a human decision.".into(),
    ];
    if last != goal {
        steps.push(format!(
            "Merge {last} into {goal} too. Both must have the same files afterwards. Check it with: git diff {goal} {last} --"
        ));
    }
    steps.push("Run the checks that the repository asks for before a commit.".into());
    steps.push("Only then push the branches listed below, and nothing else.".into());
    format!(
        "conflict:{}
{}

{}

{}

Branches:
{}",
        keys.join(","),
        conflicts.join("\n"),
        numbered(&steps),
        leave_alone(segments),
        branches.join("\n"),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn read(value: Value) -> Option<Pull> {
        serde_json::from_value(value).ok()
    }

    #[test]
    fn only_an_open_pull_request_has_to_say_everything() {
        let state = |state: &str| read(json!({"number": 1, "state": state, "baseRefName": "main"}));
        assert_eq!(state("MERGED").unwrap().state, State::Merged);
        let base_ref_name = Word::try_from("main".to_string()).unwrap();
        let closed = State::Closed { base_ref_name };
        assert_eq!(state("CLOSED").unwrap().state, closed);
        assert_eq!(state("OPEN"), None);
    }

    /// GitHub may add a value for what nobody here looks at.
    #[test]
    fn whether_a_closed_one_can_be_merged_does_not_matter() {
        let pull = json!({"number": 1, "state": "CLOSED", "baseRefName": "main", "mergeable": "NEW", "baseRef": null});
        assert!(read(pull).is_some());
    }
}
