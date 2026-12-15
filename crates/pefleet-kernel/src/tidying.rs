//! What the queue alone says about cleaning up after a goal that is over. Whether its work is merged, and what its
//! worker does, is for the caller to find out.

use crate::config::Config;
use crate::event::By;
use crate::json::{get, items, truthy, unique};
use crate::queue::{Goal, Queue, Step};
use crate::rules::{dependency, strings};
use crate::status::{Status, Time};
use serde_json::Value;
use std::path::Path;

/// What cleaning up has to do next for a goal
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    /// It is not done, or it never had a worktree. A person removes it.
    Nothing,
    /// The worktree may go, if the work is merged and the worker is free.
    Worktree,
    /// The worktree is gone, whoever removed it. The entry may go too.
    Entry,
    /// Not now, because of something that comes to an end. The text says what.
    Later(String),
    /// Other goals name this one in `after`.
    Needed(Vec<String>),
    /// The work was taken over, so a person decides.
    Adopted,
}

/// Another goal that uses the branch of a goal
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BranchUse {
    Free,
    Unfinished(String),
    Done(String),
}

fn is_done(goal: &Goal) -> bool {
    matches!(goal.status(), Status::Done { .. })
}

/// Is this the name of the branch, or of a commit that is found through it, such as `branch~1`?
pub fn names(reference: &str, branch: &str) -> bool {
    let name = reference.strip_prefix("refs/").unwrap_or(reference);
    let name = name.strip_prefix("heads/").unwrap_or(name);
    // Some file systems ignore case, and then it is the same branch.
    name.get(..branch.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(branch))
        && matches!(
            name[branch.len()..].chars().next(),
            None | Some('~' | '^' | '@' | ':')
        )
}

impl Queue {
    pub fn tidy_next(&self, goal: &Goal) -> Next {
        let worktree = goal.text("worktree");
        if !is_done(goal) || (worktree.is_none() && goal.get("cleaned_at").is_null()) {
            return Next::Nothing;
        }
        if goal.has_errand() {
            return Next::Later("its worker is on an errand".into());
        }
        if let Some(check) = goal.running_check() {
            return Next::Later(format!("its check {} still runs", check.name));
        }
        // The numbers are stored in the entry, and without its directory the agent may not find its records.
        if goal.wants_count() {
            return Next::Later("its tokens are not counted yet".into());
        }
        let mut others = self.goals().iter().filter(|g| g.id() != goal.id());
        let Some(worktree) = worktree else {
            // Such a goal may start from the branch.
            let needed = self.named_by(goal.id());
            return match needed.is_empty() {
                true => Next::Entry,
                false => Next::Needed(needed),
            };
        };
        if !goal.get("adopted").is_null() {
            return Next::Adopted;
        }
        let inside = |other: &Goal| {
            // A goal that is done can still have work to do there.
            let over = is_done(other) && !other.has_errand() && other.running_check().is_none();
            let mut places = other.places();
            !over && places.any(|place| Path::new(place).starts_with(worktree))
        };
        match others.find(|other| inside(other)) {
            Some(other) => Next::Later(format!("{} works in its worktree", other.id())),
            None => Next::Worktree,
        }
    }

    /// The other goals that name this one in `after`, whatever they do now. Without its entry, the queue would be
    /// invalid.
    pub(crate) fn named_by(&self, id: &str) -> Vec<String> {
        let names = |other: &&Goal| strings(other.get("after")).any(|dep| dependency(&dep).0 == id);
        let others = self.goals().iter().filter(|other| other.id() != id);
        unique(others.filter(names).map(|g| g.id().into()).collect())
    }

    /// Does another goal use the branch of this one, to work on, to start from or to merge into? This does not ask
    /// whether it is the same repository. Then the branch stays although it could go, and that loses nothing.
    pub fn branch_use(&self, goal: &Goal, config: &Config) -> BranchUse {
        let Some(branch) = goal.text("branch") else {
            return BranchUse::Free;
        };
        let uses = |other: &&Goal| {
            let usual = format!("{}{}", config.branch_prefix, other.id());
            let own = other.text("branch").unwrap_or(&usual);
            let others = [Some(own), other.text("base"), other.text("target")];
            others.into_iter().flatten().any(|name| names(name, branch))
        };
        let others = self.goals().iter().filter(|g| g.id() != goal.id());
        let (done, unfinished): (Vec<&Goal>, Vec<&Goal>) =
            others.filter(uses).partition(|g| is_done(g));
        match (unfinished.first(), done.first()) {
            (Some(other), _) => BranchUse::Unfinished(other.id().into()),
            (None, Some(other)) => BranchUse::Done(other.id().into()),
            (None, None) => BranchUse::Free,
        }
    }
}

impl Goal {
    /// The directories that its worker uses, as they were written down. Other names can stand for the same ones.
    pub fn places(&self) -> impl Iterator<Item = &str> {
        let keys = ["cwd", "workdir", "worktree"];
        keys.into_iter().filter_map(|key| self.text(key))
    }

    /// Since when its commits count as the result: the last `reset`. 0 if there was none
    pub fn begun_at(&self) -> Time {
        self.int("reset_at")
    }

    /// Did the goal end with the approval of a person, and has nothing happened to it since? Approvals stay for good,
    /// also after `reset`, and one of an earlier gate says nothing about the result.
    pub fn approved_at_the_end(&self) -> bool {
        let Some(last) = items(self.get("approvals")).last() else {
            return false;
        };
        let Some(at) = get(last, "at").as_i64() else {
            return false;
        };
        // Conditions or another program may not have seen that the result is only on the screen.
        if By::of(get(last, "via").as_str().unwrap_or_default()) != By::Person {
            return false;
        }
        // Times are in seconds, and work after an earlier gate can be done in the same one.
        let end = self.step(self.step_count().saturating_sub(1));
        let at_the_end = |end: Step| end.is_gate() && get(last, "gate") == end.name().as_str();
        end.is_some_and(at_the_end)
            && self.get("done_at").as_i64() == Some(at)
            && self.int("started_at") < at
            && self.int("marked_by_human_at") < at
    }

    /// The commit of its branch that a follower has found to be merged, if that has opened a gate since the last
    /// `reset`. git may not be able to prove it, as after a squash.
    pub fn merged_commit(&self) -> Option<&str> {
        let approvals = items(self.get("approvals")).iter();
        let follower = |approval: &&Value| {
            By::of(get(approval, "via").as_str().unwrap_or_default()) == By::Follower
        };
        let last = approvals.rev().find(follower)?;
        let is_new = get(last, "at")
            .as_i64()
            .is_some_and(|at| at > self.begun_at());
        get(last, "commit").as_str().filter(|_| is_new)
    }

    /// Was a step that the goal got to allowed to push? Then the work may be merged elsewhere, in a way that the
    /// repository does not show.
    pub fn may_have_pushed(&self) -> bool {
        self.steps_so_far().any(|step| step.flag("push"))
    }

    /// Has cleaning up removed the worktree by itself, because the work was merged? Then no person has said that the
    /// goal is over.
    pub fn tidied(&self) -> bool {
        truthy(self.get("tidied"))
    }

    /// Why cleaning up did not work the last time
    pub fn kept(&self) -> Option<&str> {
        get(self.get("kept"), "why").as_str()
    }

    /// Is it time to try again? The reason may have gone.
    pub fn kept_for_now(&self, config: &Config, now: Time) -> bool {
        let at = get(self.get("kept"), "at").as_i64();
        at.is_some_and(|at| (0..config.watch_secs).contains(&(now - at)))
    }
}
