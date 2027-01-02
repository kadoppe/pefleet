//! Changing a goal that is in the queue: what it waits for, its prompt, its theme, its steps and its place

use serde_json::Value;

use super::{Done, Work};
use crate::effect::Refusal;
use crate::event::Spot;
use crate::json::{get, items, text, unique};
use crate::problems::{CYCLE, is_theme};
use crate::queue::{Goal, Queue};
use crate::rules::dependency;
use crate::status::Status;
use crate::waits::in_words;

/// What a person wants to be different
pub(super) struct Wish<'a> {
    pub id: &'a str,
    pub after: &'a [String],
    pub not_after: &'a [String],
    pub prompt: Option<&'a str>,
    /// An empty one takes it away.
    pub theme: Option<&'a str>,
    pub place: Option<&'a Spot>,
    pub steps: Option<&'a Value>,
    /// What the person calls these steps
    pub pipeline: &'a str,
}

fn no<T>(why: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal::no(why))
}

fn names(steps: &[Value]) -> Vec<String> {
    steps.iter().map(|step| text(get(step, "name"))).collect()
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
        // Before the place, because it decides who goes first all the same.
        if let Some(theme) = wish.theme {
            self.change_theme(id, theme);
        }

        let mut waits_anew = false;
        if let Some(steps) = wish.steps {
            waits_anew = self.change_steps(wish, steps, &old_problems)?;
        }
        let problems = self.only_old_problems(&old_problems)?;

        if let Some(spot) = wish.place {
            self.put_ahead(id, spot, false)?;
        }
        if self.queue == before {
            return Ok(());
        }
        let other_after = !wish.after.is_empty() || !wish.not_after.is_empty();
        if !problems.is_empty() {
            let problems = problems.join("\n");
            self.reply(format!(
                "The queue still has problems, so run and tick refuse it:\n{problems}"
            ));
        } else if other_after || wish.theme.is_some() || wish.place.is_some() || waits_anew {
            self.reply_what_now(id, wish.place.is_some());
        }
        Ok(())
    }

    /// The problems of the queue, all of which were there before the change
    fn only_old_problems(&self, old: &[String]) -> Result<Vec<String>, Refusal> {
        let problems = self.check_problems()?;
        let is_new = |line: &&String| !line.starts_with(CYCLE) && !old.contains(line);
        let new: Vec<String> = problems.iter().filter(is_new).cloned().collect();
        if !new.is_empty() {
            return Err(Refusal::problems(&new));
        }
        self.queue.check_types().map_err(Refusal::damaged)?;
        Ok(problems)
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

    /// Give a goal what it has not begun from another pipeline. Says whether it now waits for a step that it did not
    /// wait for before.
    fn change_steps(
        &mut self,
        wish: &Wish,
        pipeline: &Value,
        old_problems: &[String],
    ) -> Result<bool, Refusal> {
        let (id, called) = (wish.id, wish.pipeline);
        let before = self.queue.clone();
        let goal = self.goal(id).clone();
        if !goal.get("step_repair").is_null() {
            return no("Keep the review and checks of the repaired goal until it finishes");
        }
        let old = items(goal.get("steps"));
        if old.is_empty() && (!goal.not_started() || goal.begun() > 0) {
            return no(format!(
                "{id} was added without a pipeline and has started, so it cannot get one"
            ));
        }
        let pipeline = items(pipeline);
        if pipeline.is_empty() {
            let why = format!("{id}: steps must be an array with at least one element");
            return Err(Refusal::problems(&[why]));
        }
        let begun = goal.begun();
        let Some((new, past)) = goal.take_over(pipeline) else {
            let begun = names(&old[..begun.min(old.len())]).join(", ");
            return no(format!(
                "{id} has begun {begun}, and {called} has none of these, so there is no place to go on from"
            ));
        };
        if new == old {
            self.reply(format!("{id} has nothing left that {called} would change"));
            return Ok(false);
        }
        if let Some(last) = begun.checked_sub(1).and_then(|i| new.get(i)) {
            if new.len() == begun && goal.step_idx() >= begun {
                let last = text(get(&pipeline[past - 1], "name"));
                return no(format!(
                    "{called} has nothing after {last}, so {id} would be done. Use done if that is right"
                ));
            }
            if new.len() > begun && *get(last, "past_limit") == true {
                let last = text(get(last, "name"));
                return no(format!(
                    "{id} has begun {last}, which has to stay its last step (past_limit)"
                ));
            }
        }
        let (old_names, new_names) = (names(old), names(&new));
        let only_in = |some: &[String], others: &[String]| -> Vec<String> {
            some.iter()
                .filter(|name| !others.contains(name))
                .cloned()
                .collect()
        };
        let gone = only_in(&old_names, &new_names);
        self.nobody_waits_for(id, &gone)?;

        self.update(id, |g| g.set("steps", new.clone()));
        self.only_old_problems(old_problems)?;
        self.can_stay_parked(&goal)?;

        let same_name = |step: &&Value| {
            let mut old = old.iter();
            old.any(|other| get(other, "name") == get(step, "name") && other != *step)
        };
        let changed: Vec<Value> = new.iter().filter(same_name).cloned().collect();
        let differences = [
            ("gone", gone.clone()),
            ("new", only_in(&new_names, &old_names)),
            ("changed", names(&changed)),
        ];
        let differences = differences.iter().filter(|(_, steps)| !steps.is_empty());
        let differences: Vec<String> = differences
            .map(|(what, steps)| format!("{what}: {}", steps.join(", ")))
            .collect();
        let all = new_names.join(", ");
        let all = match old.is_empty() || differences.is_empty() {
            true => all,
            false => format!("{all} ({})", differences.join("; ")),
        };
        self.log(format!("CHANGE {id}: steps {all}"));
        self.reply(format!("{id}: {all}"));
        if new.len() == begun && old.len() > begun {
            // A wrong pipeline is easy to name, and the goal may have lost its gate.
            let last = new_names.last().cloned().unwrap_or_default();
            self.reply(format!(
                "Nothing comes after {last} now, so {id} is done after that"
            ));
        }
        let missed = only_in(&names(&pipeline[..past]), &new_names);
        if !missed.is_empty() {
            let missed = missed.join(", ");
            self.reply(format!(
                "It is past the place of these, so it does not get them: {missed}"
            ));
        }

        // A goal without a worker can lose a step that it was sent back to, and any goal one that a person has said
        // something about when they approved a gate before it.
        let is_work = |steps: &[Value], name: &String| {
            let mut steps = steps.iter();
            steps.any(|step| text(get(step, "name")) == *name && get(step, "type") != "gate")
        };
        let is_lost = |step: &String| {
            let was = is_work(old, step) || old.is_empty() && step == "main";
            was && !is_work(&new, step)
        };
        let again = match goal.not_started() {
            true => "Put it into the prompt with --prompt if it still counts",
            false => {
                "It is still in queue.json. If it counts, say it again with approve --tell at a gate, or with continue"
            }
        };
        for (key, what) in [("feedback", "feedback"), ("instructions", "text")] {
            let lost = items(goal.get(key)).iter();
            let lost = lost.filter(|it| get(it, "delivered_at").is_null());
            let lost = unique(lost.map(|it| text(get(it, "step"))).collect());
            let lost: Vec<String> = lost.into_iter().filter(is_lost).collect();
            if !lost.is_empty() {
                let lost = lost.join(", ");
                self.reply(format!(
                    "Its worker does not get your {what} for {lost}. {again}"
                ));
            }
        }

        let waits_anew = self.take_the_place(&goal);
        self.update(id, |g| {
            gone.iter().for_each(|step| g.del_in("reached", step))
        });
        self.reply_who_waits(&before);
        Ok(waits_anew)
    }

    /// Another goal can wait for a step that would go.
    fn nobody_waits_for(&self, id: &str, gone: &[String]) -> Done {
        let mut lines = Vec::new();
        for goal in self.queue.goals() {
            for dep in items(goal.get("after")).iter().map(text) {
                let (other, step) = dependency(&dep);
                if other != id || !step.is_some_and(|step| gone.iter().any(|name| name == step)) {
                    continue;
                }
                let who = goal.id();
                let option = match goal.not_started() {
                    true => format!("--after {id}@STEP"),
                    false => format!("--not-after {id}"),
                };
                lines.push(format!(
                    "{who} waits for {dep}. Change that first: pefleet change {who} {option}"
                ));
            }
        }
        match lines.is_empty() {
            true => Ok(()),
            false => no(lines.join("\n")),
        }
    }

    /// A goal that was parked before it started holds what its first step needs. That can be more now.
    fn can_stay_parked(&self, was: &Goal) -> Done {
        let (goal, park_holds) = (self.goal(was.id()), self.config.park_holds);
        if !matches!(goal.status(), Status::Park { .. }) || !park_holds {
            return Ok(());
        }
        let kept = was.holds(park_holds);
        let taken = self.queue.taken_for(goal, &kept, self.config);
        // What it holds already is not taken from anybody, also if a person has lowered the number of places since.
        let mut needs = goal.needs();
        needs.retain(|name| taken.contains(name) && !kept.contains(name));
        match needs.is_empty() {
            true => Ok(()),
            false => no(format!(
                "{} is parked and holds its resources, but another goal has or gets {}. Try again later",
                goal.id(),
                needs.join(", ")
            )),
        }
    }

    /// If a goal only waited for a step that is another one now, it arrives there. `was` is the goal before that.
    fn take_the_place(&mut self, was: &Goal) -> bool {
        let (id, now, park_holds) = (was.id(), self.now, self.config.park_holds);
        let goal = self.goal(id);
        let step = |goal: &Goal| items(goal.get("steps")).get(was.step_idx()).cloned();
        let same_step = step(was) == step(goal);
        if !matches!(was.status(), Status::Waiting { .. }) || same_step {
            return false;
        }
        let kept = was.holds(park_holds);
        let held = self.queue.held_from(was, self.config);
        let taken = self.queue.taken_for(goal, &kept, self.config);
        let old = was.step_name();
        if goal.step_name() == old && !goal.is_gate() {
            self.update(id, |g| g.wait_turn(&kept, &taken));
            return true;
        }
        self.update(id, |g| g.arrive_instead(&old, &kept, &held, &taken, now));
        if !self.goal(id).is_gate() {
            return true;
        }
        self.arrive_at_gate(id);
        let goal = self.goal(id);
        if goal.asks_conditions() {
            self.reply_if_due(id);
        } else {
            let gate = goal.step_label();
            self.reply(format!("It waits for a person at {gate}"));
        }
        false
    }

    /// Which goals can start because another one has got to a step, or cannot any more
    fn reply_who_waits(&mut self, before: &Queue) {
        let free = |queue: &Queue, goal: &Goal| queue.unmet_after(goal).is_empty();
        let (mut can, mut cannot) = (Vec::new(), Vec::new());
        for goal in self.queue.goals() {
            if goal.status() != Status::Pending {
                continue;
            }
            match (free(before, goal), free(&self.queue, goal)) {
                (false, true) => can.push(goal.id()),
                (true, false) => cannot.push(goal.id()),
                _ => {}
            }
        }
        let lines = [
            ("These can start now", can),
            ("These wait for it again", cannot),
        ];
        let lines = lines.iter().filter(|(_, who)| !who.is_empty());
        let lines: Vec<String> = lines
            .map(|(what, who)| format!("{what}: {}", who.join(", ")))
            .collect();
        lines.into_iter().for_each(|line| self.reply(line));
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
            if !is_new {
                // Being in front does not help against the focus, and whoever says it again may not know that.
                let others = match spot {
                    Spot::AheadOf(other) => vec![other.clone()],
                    Spot::First => self.queue.goals().iter().map(|g| g.id().into()).collect(),
                };
                let first = self.first_by_theme(id, &others);
                first.into_iter().for_each(|line| self.reply(line));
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

        let (goal, config) = (self.goal(id), self.config);
        let first = self.queue.first_all_the_same(goal, &passed, config);
        let groups = [(first.urgent, "urgent"), (first.further_on, "further on")];
        let mut lines: Vec<String> = groups
            .into_iter()
            .filter(|(who, _)| !who.is_empty())
            .map(|(who, why)| {
                let who = who.join(", ");
                format!("These go first all the same, because they are {why}: {who}")
            })
            .collect();
        lines.extend(self.first_by_theme(id, &passed));
        lines.into_iter().for_each(|line| self.reply(line));
        Ok(())
    }

    /// Which of these go before the goal because of the focus, for a person who has given it a place
    fn first_by_theme(&self, id: &str, among: &[String]) -> Option<String> {
        let goal = self.goal(id);
        let first = self.queue.first_all_the_same(goal, among, self.config);
        let why = match self.queue.place_in_focus(goal) {
            Some(_) => "earlier in the focus",
            None => "in focus",
        };
        let who = first.in_focus.join(", ");
        (!who.is_empty()).then(|| {
            format!(
                "These go first all the same, because their theme is {why}: {who}. Only the person can change that, with focus or urgent"
            )
        })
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
                    false => format!("Waiting for: {}", in_words(&on).replace(',', ", ")),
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

/// Is it too late for what a person wants? Only a theme, a place and repairs still mean something later.
fn may_change(goal: &Goal, wish: &Wish) -> Done {
    let (id, status) = (goal.id(), goal.status_text());
    // A malformed one makes the whole queue invalid, also that of a done goal.
    let repairs_theme =
        wish.theme == Some("") && goal.theme().is_some_and(|theme| !is_theme(theme));
    let only_repair = wish.after.is_empty()
        && wish.prompt.is_none()
        && (wish.theme.is_none() || repairs_theme)
        && wish.place.is_none()
        && wish.steps.is_none();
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
