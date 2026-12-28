//! Goals that come into the queue and leave it

use super::{Done, Work, stale};
use crate::effect::{Effect, Refusal};
use crate::event::{AdoptedAgent, Again, Asked, Spot};
use crate::issues::TakenBy;
use crate::json::{Map, get, text};
use crate::problems::branch_clashes;
use crate::queue::{Goal, Stamp};
use crate::status::Status;
use crate::text::agent_name;
use crate::tidying::Next;
use crate::usage::Answers;
use serde_json::{Value, json};

/// Work that was started without pefleet, and what the caller knows about it
pub(super) struct Adoption<'a> {
    pub goal: &'a Map,
    pub at: usize,
    pub commit: &'a str,
    pub park: Option<&'a str>,
    pub note: Option<&'a str>,
    pub asked: &'a [Asked],
    pub agent: Option<&'a AdoptedAgent>,
    pub uses_place: Option<&'a str>,
    pub uses_branch: Option<&'a str>,
}

/// Goals that were made from the issue of a new goal before
struct Earlier {
    /// All of them, for a person
    words: String,
    /// Those that only planned the work and are done or gone
    ended: Vec<String>,
    /// Those that only planned the work so far and wait at their last gate
    waiting: Vec<String>,
}

impl Earlier {
    /// Why no second goal is made after one that only planned. It names no pipeline, because they differ between
    /// repositories.
    fn only_planned(&self) -> String {
        let group = |ids: &[String], did: &str, does: &str| match ids {
            [] => None,
            [one] => Some(format!("{one} {did} at its last gate")),
            more => Some(format!("{} {does} at their last gates", more.join(", "))),
        };
        let said = [
            group(&self.ended, "ended", "ended"),
            group(&self.waiting, "waits", "wait"),
        ];
        let said: Vec<String> = said.into_iter().flatten().collect();
        let who = match self.ended.len() + self.waiting.len() {
            1 => "it",
            _ => "they",
        };
        let approving = match self.waiting.is_empty() {
            true => "",
            false => " Approving does not change that.",
        };
        format!(
            "this issue was taken before, by {}. {} without a commit, so {who} only planned the work.{approving} One goal can do both: a gate after the design, and the work after a yes there, as in a pipeline that goes on after that gate. Add that next time, and a pipeline that ends after the design only when the design is split into goals with issues of their own. To add this goal all the same: --again --after-plan",
            self.words,
            said.join(", and ")
        )
    }
}

impl Work<'_> {
    fn put_in(&mut self, goal: &Map) -> Result<String, Refusal> {
        let id = goal.get("id").and_then(Value::as_str);
        let id = id.ok_or(Refusal::no("cannot parse the arguments"))?;
        self.queue.goals.push(Goal(goal.clone()));
        Ok(id.to_string())
    }

    pub fn add(&mut self, goal: &Map, place: Option<&Spot>, again: Again) -> Done {
        // Before the goal is there, because an earlier one from the same issue can have had its ID
        let earlier = self.earlier_from(goal);
        let id = self.put_in(goal)?;
        let mut problems = self.check_problems()?;
        problems.extend(branch_clashes(
            &self.queue.to_json(),
            &self.config.branch_prefix,
        ));
        if !problems.is_empty() {
            return Err(Refusal::problems(&problems));
        }
        self.queue.check_types().map_err(Refusal::damaged)?;
        match self.take_issue(&id, earlier, again)? {
            Some(url) => self.reply(format!("Added {id}, from {url}")),
            None => self.reply(format!("Added {id}")),
        }
        self.reply_theme(&id);
        if let Some(spot) = place {
            self.put_ahead(&id, spot, true)?;
            self.reply_what_now(&id, true);
        }
        Ok(())
    }

    /// Which goals were made from the issue of this one before. `None` if there are none.
    fn earlier_from(&self, goal: &Map) -> Result<Option<Earlier>, String> {
        let Some(from) = goal.get("from").filter(|from| !from.is_null()) else {
            return Ok(None);
        };
        let taken = self.queue.taken()?;
        let mut taken = taken.iter().filter(|taken| get(from, "item") == taken.item);
        Ok(taken.next().map(|taken| {
            let planned = taken.goals.iter().filter(|by| by.planned);
            let (waiting, ended) = planned.partition(|by| by.status.as_deref() == Some("gate"));
            let ids = |list: Vec<&TakenBy>| list.iter().map(|by| by.goal.to_string()).collect();
            Earlier {
                words: taken.in_words(),
                ended: ids(ended),
                waiting: ids(waiting),
            }
        }))
    }

    /// The goal and the note that its issue was taken get into the queue together, so a crash leaves both or neither.
    /// Returns the address of the issue, if there is one.
    fn take_issue(
        &mut self,
        id: &str,
        earlier: Result<Option<Earlier>, String>,
        again: Again,
    ) -> Result<Option<String>, Refusal> {
        let from = self.goal(id).get("from");
        if from.is_null() {
            return Ok(None);
        }
        let of = |key| get(from, key).as_str().filter(|text| !text.is_empty());
        let (Some(item), Some(url)) = (of("item"), of("url")) else {
            return Err(Refusal::no(format!("{id}: from needs an item and a url")));
        };
        if let Some(earlier) = earlier.map_err(Refusal::no)? {
            if !again.after_plan && !(earlier.ended.is_empty() && earlier.waiting.is_empty()) {
                return Err(Refusal::no(earlier.only_planned()));
            }
            if !again.again {
                let by = earlier.words;
                return Err(Refusal::no(format!(
                    "this issue was taken before, by {by}. For another goal from it: --again"
                )));
            }
        }
        let (item, url) = (item.to_string(), url.to_string());
        let entry = self.goal(id).text("project_entry").map(str::to_owned);
        self.queue
            .take(&item, &url, id, self.now)
            .map_err(Refusal::no)?;
        self.queue.admitted(&item, id, entry);
        Ok(Some(url))
    }

    /// Put the work into the queue at a later step, as if pefleet had brought it there.
    pub fn adopt(&mut self, new: &Adoption) -> Done {
        let now = self.now;
        let id = self.put_in(new.goal)?;
        let problems = self.check_problems()?;
        if !problems.is_empty() {
            return Err(Refusal::problems(&problems));
        }
        self.queue.check_types().map_err(Refusal::damaged)?;

        let worktree = new.goal.get("worktree").cloned().unwrap_or_default();
        let place = text(&worktree);
        // A done goal counts here, because clean would remove the worktree.
        let mut others = self.queue.goals().iter().filter(|g| g.id() != id);
        let same_place = |g: &&Goal| !worktree.is_null() && *g.get("worktree") == worktree;
        if let Some(other) = others.find(same_place) {
            let other = other.id();
            return Err(Refusal::no(format!(
                "the goal {other} uses this worktree: {place}"
            )));
        }
        // A goal that has not started would find the worktree at its own place, and use it.
        if let Some(other) = new.uses_place {
            return Err(Refusal::no(format!(
                "the goal {other} will use this worktree: {place}"
            )));
        }
        let branch = new.goal.get("branch").map(text).unwrap_or_default();
        if let Some(other) = new.uses_branch {
            return Err(Refusal::no(format!(
                "the goal {other} uses the branch {branch}"
            )));
        }
        let Some(step) = self.goal(&id).step(new.at) else {
            return Err(Refusal::no(format!("there is no step {}", new.at)));
        };
        let name = step.name();
        if step.is_gate() && new.park.is_some() {
            return Err(Refusal::no(format!(
                "{name} is a gate, where the goal waits for a person anyway. Use --note to say what they have to decide"
            )));
        }
        if !step.is_gate() && new.note.is_some() {
            return Err(Refusal::no(format!(
                "{name} is a work step, and a note is for a gate. Use --park to stop there with a reason"
            )));
        }

        let asked: Vec<Value> = new.asked.iter().map(|a| json!(a)).collect();
        let name = agent_name(&id);
        self.update(&id, |g| {
            g.object("adopted").insert("at".into(), now.into());
            if !worktree.is_null() {
                g.object("adopted")
                    .insert("worktree".into(), worktree.clone());
            }
            g.adopted(
                new.at,
                new.commit,
                new.park.unwrap_or_default(),
                new.note,
                &asked,
                now,
            );
            if let Some(agent) = new.agent {
                g.set("agent", name.as_str());
                g.set("pane", agent.pane.as_str());
                g.set("workdir", agent.workdir.as_str());
                let record = json!({"name": old_name(agent, &name), "pane": agent.pane});
                g.object("adopted").insert("agent".into(), record);
            }
        });
        if self.goal(&id).get("status") == "park" {
            self.parks
                .insert(id.clone(), crate::times::ParkReason::AdoptedPark);
        }
        let held = self.queue.held_except(&id, self.config);
        let goal = self.goal(&id);
        let mut taken = goal.holds(self.config.park_holds);
        taken.retain(|r| held.contains(r));
        if !taken.is_empty() {
            let taken = taken.join(", ");
            return Err(Refusal::no(format!(
                "another goal holds resources that {id} would hold from now on: {taken}"
            )));
        }

        let quick = match goal.needs_quick_decision() {
            true => ", quick decision",
            false => "",
        };
        let place = format!("{} ({}{quick})", goal.step_label(), goal.status_text());
        let agent = new.agent.map_or(String::new(), |a| {
            format!(
                ", agent {} is now {name}",
                old_name(a, &name).unwrap_or(&a.pane)
            )
        });
        self.log(format!("ADOPT {id}: at {place}, branch {branch}{agent}"));
        // Whoever writes a note wants somebody to read it.
        if new.note.is_some() {
            let (_, body) = self.gate_in_words(&id);
            self.notify_gate(&id, body);
        }
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> Done {
        let Some(goal) = self.queue.goal(id) else {
            return Err(Refusal::no(format!("no such goal: {id}")));
        };
        if matches!(goal.status(), Status::Launching | Status::Running { .. }) {
            let why = format!("{id} is running. Stop it first (done or reset)");
            return Err(Refusal::no(why));
        }
        if goal.has_errand() {
            return Err(Refusal::no(format!(
                "the worker of {id} is on an errand. Cancel it first (reject, done or reset)"
            )));
        }
        self.not_checked(goal)?;
        let named_by = self.queue.named_by(id);
        // `change` needs a queue that the rules can read. Without one, the damaged goal has to go first.
        let can_change = self.queue.check_usable().is_ok();
        if can_change && !named_by.is_empty() {
            return Err(Refusal::no(how_to_forget(id, &named_by, "first")));
        }
        self.take_out(id);
        self.effects.push(Effect::RemoveState { goal: id.into() });
        self.reply(format!("Removed {id}"));
        if !named_by.is_empty() {
            self.reply(how_to_forget(id, &named_by, "next"));
        }
        Ok(())
    }

    /// Take a goal out of the queue.
    fn take_out(&mut self, id: &str) {
        // What has passed a gate unseen stays on record. If several goals have this ID, all of them are removed, so
        // the records of all are kept.
        let gone = self.queue.goals().iter().filter(|g| g.id() == id);
        let opened = gone.flat_map(|goal| {
            goal.openings().map(|approval| {
                let mut kept = approval.clone();
                kept["goal"] = id.into();
                if !goal.get("repo").is_null() {
                    kept["repo"] = goal.get("repo").clone();
                }
                kept
            })
        });
        let opened = opened.collect();
        self.queue.keep_opened(opened);
        // That a goal only planned has to outlast it, because the next goal from its issue is made after it has gone. One
        // that only waited at its gate was given up. A goal that leaves otherwise ends an older note for its ID.
        let gone = self.queue.goals().iter().filter(|g| g.id() == id);
        let notes = gone.filter_map(|goal| {
            let item = get(goal.get("from"), "item").as_str()?;
            let done = matches!(goal.status(), Status::Done { .. });
            Some((item.to_string(), done && goal.only_planned()))
        });
        let notes: Vec<(String, bool)> = notes.collect();
        for (item, planned) in notes {
            self.queue.left_issue(&item, id);
            self.queue.note_plan(&item, id, planned);
        }
        self.queue.goals.retain(|g| g.id() != id);
    }

    /// Without its workdir the goal is no longer watched, so no errand can start while the worktree goes away.
    pub fn clean(&mut self, id: &str, tidying: Option<&Stamp>) -> Done {
        if let Some(seen) = tidying {
            self.unmoved(id, seen)?;
            if self.queue.tidy_next(self.goal(id)) != Next::Worktree {
                return Err(Refusal::no(format!("{id}: its worktree has to stay")));
            }
        }
        let done = |g: &&Goal| matches!(g.status(), Status::Done { .. });
        let Some(goal) = self.queue.goal(id).filter(done) else {
            return Err(Refusal::no(format!("{id}: kept, because it is not done")));
        };
        let Some(worktree) = goal.text("worktree") else {
            if !goal.tidied() {
                return Err(Refusal::no(format!("{id}: has no worktree")));
            }
            // It is merged no more, and a person says that it is over all the same.
            self.update(id, |g| g.del(&["tidied"]));
            return Ok(());
        };
        if goal.has_errand() {
            return Err(Refusal::no(format!(
                "{id}: kept, because its worker is on an errand (done cancels it)"
            )));
        }
        if let Some(check) = goal.running_check() {
            let check = check.name;
            return Err(Refusal::no(format!(
                "{id}: kept, because its check {check} still runs. Try again when it has ended"
            )));
        }
        self.effects.push(Effect::RemoveWorktree {
            goal: id.into(),
            worktree: worktree.into(),
            repo: goal.get("repo").clone(),
            workspace: goal.get("workspace").clone(),
            tidying: tidying.is_some(),
        });
        self.update(id, |g| {
            let workdir = g.get("workdir").clone();
            if !workdir.is_null() {
                g.set("cleaning", workdir);
            }
            g.del(&["workdir", "tidied"]);
            if tidying.is_some() {
                g.set("tidied", true);
            }
        });
        Ok(())
    }

    /// A goal that has moved on may have another worktree by now. It only gets back what `clean` took from it.
    pub fn cleaned(&mut self, id: &str, seen: &Stamp, removed: bool, why: Option<&str>) -> Done {
        let goal = self.queue.goal(id).ok_or_else(|| stale(id))?;
        let unmoved = self.unmoved(id, seen);
        if !removed {
            self.update(id, |g| {
                let workdir = g.get("cleaning").clone();
                if !workdir.is_null() && g.get("workdir").is_null() {
                    g.set("workdir", workdir);
                }
                g.del(&["cleaning", "tidied"]);
            });
            if let (Ok(()), Some(why)) = (unmoved, why) {
                self.note_kept(id, why);
            }
            return Ok(());
        }
        unmoved.map_err(|stale| Refusal {
            text: format!(
                "INFO {id}: its worktree was removed, but a person has changed the goal in the meantime"
            ),
            ..stale
        })?;
        // A second clean at the same time was faster.
        if goal.text("worktree").is_none() {
            return Err(stale(id));
        }
        let (worktree, branch) = (text(goal.get("worktree")), text(goal.get("branch")));
        let now = self.now;
        self.update(id, |g| {
            g.set("cleaned_at", now);
            g.del(&[
                "worktree",
                "workdir",
                "workspace",
                "pane",
                "cleaning",
                "kept",
            ]);
            g.del_in("adopted", "worktree");
        });
        self.log(format!(
            "CLEAN {id}: removed the worktree {worktree} (branch {branch})"
        ));
        Ok(())
    }

    pub fn keep(&mut self, id: &str, seen: &Stamp, why: &str) -> Done {
        self.unmoved(id, seen)?;
        if self.queue.tidy_next(self.goal(id)) == Next::Nothing {
            return Err(Refusal::no(format!("{id}: nothing is cleaned up")));
        }
        self.note_kept(id, why);
        Ok(())
    }

    /// Tell a person once for each reason.
    fn note_kept(&mut self, id: &str, why: &str) {
        let known = self.goal(id).kept() == Some(why);
        let now = self.now;
        self.update(id, |g| g.set("kept", json!({"why": why, "at": now})));
        if !known {
            self.log(format!("KEEP {id}: {why}"));
            self.notify(format!("pefleet: {id} cannot be cleaned up"), why.into());
        }
    }

    pub fn retire(&mut self, id: &str, seen: &Stamp) -> Done {
        self.unmoved(id, seen)?;
        if self.queue.tidy_next(self.goal(id)) != Next::Entry {
            return Err(Refusal::no(format!("{id}: its entry has to stay")));
        }
        self.take_out(id);
        Ok(())
    }

    /// Store what a done goal has used, before the agent throws its records away.
    pub fn counted(&mut self, id: &str, answers: &Answers) -> Done {
        let goal = self.queue.goal(id).filter(|goal| goal.wants_count());
        let mut goal = goal.ok_or_else(|| stale(id))?.clone();
        if !goal.store_usage(answers) {
            return Err(stale(id));
        }
        self.update(id, |g| *g = goal.clone());
        Ok(())
    }
}

fn how_to_forget(id: &str, named_by: &[String], when: &str) -> String {
    let lines = named_by.iter().map(|other| {
        format!(
            "{other} comes after {id}. Change that {when}: pefleet change {other} --not-after {id}"
        )
    });
    lines.collect::<Vec<String>>().join("\n")
}

/// The name that the agent had before, if it was another one
fn old_name<'a>(agent: &'a AdoptedAgent, name: &str) -> Option<&'a str> {
    let old = agent.old_name.as_deref();
    old.filter(|old| !old.is_empty() && *old != name)
}
