//! Changing a goal that is in the queue: what it waits for, its prompt and its place

use super::{Done, Work};
use crate::effect::Refusal;
use crate::event::Spot;
use crate::json::{items, text};
use crate::problems::CYCLE;
use crate::queue::{Goal, Queue};
use crate::rules::dependency;
use crate::status::Status;

/// What a person wants to be different
pub(super) struct Wish<'a> {
    pub id: &'a str,
    pub after: &'a [String],
    pub not_after: &'a [String],
    pub prompt: Option<&'a str>,
    pub place: Option<&'a Spot>,
}

fn no<T>(why: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal::no(why))
}

fn is_done(goal: &Goal) -> bool {
    matches!(goal.status(), Status::Done { .. })
}

impl Work<'_> {
    /// All of it or nothing. A problem that the queue has already does not stand in the way: this can be its repair.
    pub fn change(&mut self, wish: &Wish) -> Done {
        let id = wish.id;
        let Some(goal) = self.queue.goal(id) else {
            return no(format!("no such goal: {id}"));
        };
        may_change(goal, wish)?;
        let before = self.queue.clone();
        let old_problems = self.check_problems()?;

        self.change_dependencies(wish)?;
        if let Some(prompt) = wish.prompt {
            self.change_prompt(id, prompt);
        }

        let problems = self.check_problems()?;
        let is_new = |line: &&String| !line.starts_with(CYCLE) && !old_problems.contains(line);
        let new: Vec<String> = problems.iter().filter(is_new).cloned().collect();
        if !new.is_empty() {
            return Err(Refusal::problems(&new));
        }
        self.queue.check_types().map_err(Refusal::no)?;

        if let Some(spot) = wish.place {
            self.put_ahead(id, spot, false)?;
        }
        if self.queue == before {
            return Ok(());
        }
        let only_prompt =
            wish.after.is_empty() && wish.not_after.is_empty() && wish.place.is_none();
        if !problems.is_empty() {
            let problems = problems.join("\n");
            self.reply(format!(
                "The queue still has problems, so run and tick refuse it:\n{problems}"
            ));
        } else if !only_prompt {
            self.reply_what_now(id, wish.place.is_some());
        }
        Ok(())
    }

    fn change_dependencies(&mut self, wish: &Wish) -> Done {
        let id = wish.id;
        if wish.after.is_empty() && wish.not_after.is_empty() {
            return Ok(());
        }
        if let Some(dep) = wish.not_after.iter().find(|dep| dep.contains('@')) {
            let other = dependency(dep).0;
            return no(format!("--not-after takes goals without a step: {other}"));
        }
        let mut named: Vec<&str> = Vec::new();
        for dep in wish.not_after.iter().chain(wish.after) {
            let other = dependency(dep).0;
            if named.contains(&other) {
                return no(format!("{other} is named twice"));
            }
            named.push(other);
        }

        let old: Vec<String> = items(self.goal(id).get("after")).iter().map(text).collect();
        let is_for = |dep: &String, other: &str| dependency(dep).0 == other;
        let mut now = old.clone();
        now.retain(|dep| !wish.not_after.iter().any(|other| is_for(dep, other)));
        for dep in wish.after {
            let other = dependency(dep).0;
            let Some(at) = now.iter().position(|known| is_for(known, other)) else {
                now.push(dep.clone());
                continue;
            };
            now[at] = dep.clone();
            let mut i = 0;
            now.retain(|known| {
                i += 1;
                i - 1 == at || !is_for(known, other)
            });
        }
        // Only a new entry can close a circle. One that was there before is not the fault of this change.
        for dep in wish.after {
            let other = dependency(dep).0;
            if old.iter().any(|known| is_for(known, other)) {
                continue;
            }
            if let Some(way) = self.queue.chain(other, id, &|_| true) {
                let way = way.join(" -> ");
                return no(format!("{id} would wait for itself: {id} -> {way}"));
            }
        }

        let same = now == old;
        let all = now.join(", ");
        if !same {
            let before = match old.is_empty() {
                true => "nothing".into(),
                false => old.join(", "),
            };
            let on = match now.is_empty() {
                true => "no other goal",
                false => &all,
            };
            self.log(format!("CHANGE {id}: waits for {on} (before: {before})"));
            let more = if now.is_empty() { " any more" } else { "" };
            self.reply(format!("{id} waits for {on}{more}"));
            self.update(id, |g| g.set("after", now.clone()));
        }
        let known = |dep: &&String| old.contains(dep) && (same || now.contains(dep));
        let known: Vec<&str> = wish.after.iter().filter(known).map(|d| &**d).collect();
        let missing = |other: &&String| !old.iter().any(|dep| is_for(dep, other));
        let missing: Vec<&str> = wish
            .not_after
            .iter()
            .filter(missing)
            .map(|d| &**d)
            .collect();
        if !known.is_empty() {
            self.reply(format!("{id} waits for {} already", known.join(", ")));
        }
        if !missing.is_empty() {
            let rest = match same && !now.is_empty() {
                true => format!(". It waits for {all}"),
                false => String::new(),
            };
            let missing = missing.join(", ");
            self.reply(format!("{id} does not wait for {missing}{rest}"));
        }
        if same {
            return Ok(());
        }
        let goal = self.goal(id);
        if !goal.not_started() {
            let how = if is_done(goal) {
                "is done"
            } else {
                "has started"
            };
            self.reply(format!("{id} {how}, so this changes nothing for its work"));
        } else if !wish.after.is_empty() {
            let in_turn = self.waiting_in_turn(id);
            if !in_turn.is_empty() {
                let in_turn = in_turn.join(", ");
                self.reply(format!("These wait for it in turn: {in_turn}"));
            }
        }
        Ok(())
    }

    /// The goals that have not started and cannot start before this one has got on
    fn waiting_in_turn(&self, id: &str) -> Vec<String> {
        let queue: &Queue = &self.queue;
        let pending = |g: &Goal| g.status() == Status::Pending;
        let goals = queue.goals().iter();
        let waits =
            |g: &&Goal| g.id() != id && pending(g) && queue.chain(g.id(), id, &pending).is_some();
        goals.filter(waits).map(|g| g.id().to_string()).collect()
    }

    fn change_prompt(&mut self, id: &str, prompt: &str) {
        let old = self.goal(id).get("prompt").clone();
        if old == prompt {
            return self.reply(format!("{id} has this prompt already"));
        }
        self.update(id, |g| g.set("prompt", prompt));
        self.log(format!("CHANGE {id}: another prompt"));
        // The log does not keep it.
        let old = text(&old);
        self.reply(format!("{id} has another prompt. The old one was:\n{old}"));
    }

    /// Put a goal ahead of others, and say whom it has passed. `is_new` says that it has only just come into the queue.
    pub(super) fn put_ahead(&mut self, id: &str, spot: &Spot, is_new: bool) -> Done {
        if let Spot::AheadOf(other) = spot {
            if other == id {
                return no(format!("{id} cannot be ahead of itself"));
            }
            match self.queue.goal(other) {
                None => return no(format!("no such goal: {other}")),
                Some(goal) if is_done(goal) => return no(format!("{other} is done")),
                Some(_) => {}
            }
        }
        let passed = self.queue.put_ahead(id, spot);
        if passed.is_empty() {
            match spot {
                _ if is_new => {}
                Spot::First => self.reply(format!("{id} is first already")),
                Spot::AheadOf(other) => {
                    self.reply(format!("{id} is ahead of {other} already"));
                }
            }
            return Ok(());
        }
        let how = if is_new { "added" } else { "moved" };
        let names = passed.join(", ");
        self.log(format!("CHANGE {id}: {how} ahead of {names}"));
        let counted = passed.iter().map(|other| match self.goal(other).passed() {
            ..2 => other.clone(),
            times => format!("{other} (passed {times} times now)"),
        });
        let counted: Vec<String> = counted.collect();
        self.reply(format!("{id} is now ahead of {}", counted.join(", ")));

        let (queue, park_holds) = (&self.queue, self.config.park_holds);
        let (urgent, further) = queue.first_all_the_same(self.goal(id), &passed, park_holds);
        let lines: Vec<String> = [(urgent, "urgent"), (further, "further on")]
            .into_iter()
            .filter(|(who, _)| !who.is_empty())
            .map(|(who, why)| {
                let who = who.join(", ");
                format!("These go first all the same, because they are {why}: {who}")
            })
            .collect();
        lines.into_iter().for_each(|line| self.reply(line));
        Ok(())
    }

    /// When a goal that a person has changed goes on. `placed` says that its place was one of the things.
    pub(super) fn reply_what_now(&mut self, id: &str, placed: bool) {
        let goal = self.goal(id);
        let last = goal.step_idx() + 1 >= goal.step_count();
        let text = match goal.status() {
            Status::Pending | Status::Waiting { .. } => {
                let next_round = self.queue.next_round(self.config);
                let on = self.queue.waits_for(goal, &next_round, self.config);
                match on.is_empty() {
                    true => {
                        "The next round starts it (use run or tick if no daemon is running)".into()
                    }
                    false => format!("Waiting for: {}", on.join(", ")),
                }
            }
            Status::Park { .. } if goal.not_started() => {
                "It is parked, so this counts after continue".into()
            }
            _ if !placed => return,
            Status::Launching | Status::Running { .. } if last => {
                "It is running, at its last step, so its place makes no difference any more".into()
            }
            Status::Launching | Status::Running { .. } => {
                "It is running. Its place counts for its next steps".into()
            }
            Status::Gate { .. } => "It is at a gate. Its place counts when it goes on".into(),
            _ => "It is parked. Its place counts when it goes on".into(),
        };
        self.reply(text);
    }
}

/// Is it too late for what a person wants? Only a place and the repair of `after` still mean something later.
fn may_change(goal: &Goal, wish: &Wish) -> Done {
    let (id, status) = (goal.id(), goal.status_text());
    let only_repair = wish.after.is_empty() && wish.prompt.is_none() && wish.place.is_none();
    if is_done(goal) && !only_repair {
        return no(format!("{id} is done"));
    }
    if goal.not_started() {
        return Ok(());
    }
    if !wish.after.is_empty() {
        return no(format!(
            "{id} has started ({status}), so it waits for no other goal any more"
        ));
    }
    if wish.prompt.is_some() {
        let instead = match goal.status() {
            Status::Gate { .. } => ". Use reject with a text",
            Status::Park { .. } => ". Use continue with a text",
            _ => "",
        };
        return no(format!(
            "{id} has started ({status}), so its prompt cannot change{instead}"
        ));
    }
    Ok(())
}
