//! The focus, and what people hear about the themes of goals

use super::{Done, Work};
use crate::effect::Refusal;
use crate::json::unique;
use crate::rules::dependency;
use crate::status::Status;
use crate::text::visible;
use crate::themes::check_names;

impl Work<'_> {
    /// Replace the whole list. The goals stay where they are in the queue.
    pub fn focus(&mut self, themes: &[String]) -> Done {
        let names: Vec<&str> = themes.iter().map(String::as_str).collect();
        check_names(&names).map_err(Refusal::no)?;
        let now = in_words(&names);
        let readable = self.queue.check_focus().is_ok();
        if !readable || self.queue.focus() != names {
            let before = match readable {
                true => in_words(&self.queue.focus()),
                false => "something that could not be read".into(),
            };
            self.queue.set_focus(themes);
            self.log(format!("FOCUS {now} (before: {before})"));
        }
        if themes.is_empty() {
            self.reply("Nothing is in focus. The order of the queue counts".into());
            return Ok(());
        }
        self.reply(format!("In focus: {now}"));
        self.reply_about_the_focus();
        Ok(())
    }

    /// What follows from a new focus for the goals that there are
    fn reply_about_the_focus(&mut self) {
        let queue = &self.queue;
        let mut lines = Vec::new();
        for entry in queue.themes() {
            if let (Some(theme), Some(_), 0) = (entry.theme, entry.place, entry.open) {
                lines.push(format!("No open goal has the theme {theme}"));
            }
        }
        let is_in = |id: &str| {
            let goal = queue.goal(id);
            goal.is_some_and(|goal| queue.place_in_focus(goal).is_some())
        };
        let first = queue.order(self.config).into_iter().map(|goal| goal.id());
        let first: Vec<&str> = first.filter(|id| is_in(id)).collect();
        if !first.is_empty() {
            lines.push(format!("These go first now: {}", first.join(", ")));
        }
        for goal in queue.goals() {
            if !goal.not_started() || !is_in(goal.id()) {
                continue;
            }
            let on = queue.unmet_after(goal).into_iter();
            let on = unique(on.map(|dep| dependency(&dep).0.to_string()).collect());
            for other in on.iter().filter(|other| !is_in(other)) {
                let id = goal.id();
                lines.push(format!("{id} waits for {other}, which is not in focus"));
            }
        }
        lines.into_iter().for_each(|line| self.reply(line));
    }

    /// What its theme means for a goal, and whether that is a new one, which can be a typing mistake
    pub(super) fn reply_theme(&mut self, id: &str) {
        let (queue, goal) = (&self.queue, self.goal(id));
        let focus = in_words(&queue.focus());
        // An urgent goal goes before every theme.
        let is_behind =
            !queue.focus().is_empty() && queue.place_in_focus(goal).is_none() && !goal.is_urgent();
        let mut lines = Vec::new();
        match goal.theme() {
            None if is_behind => lines.push(format!(
                "It has no theme, so goals of these go first: {focus}"
            )),
            None => {}
            Some(theme) if queue.place_in_focus(goal).is_some() => {
                lines.push(format!("Its theme {theme} is in focus"));
            }
            Some(theme) => {
                if is_behind {
                    lines.push(format!(
                        "Its theme {theme} is not in focus, so goals of these go first: {focus}"
                    ));
                }
                let mut others = queue.goals().iter().filter(|other| other.id() != id);
                let is_new = !others.any(|other| other.theme() == Some(theme));
                let known = queue.themes().into_iter().filter_map(|entry| entry.theme);
                let known = known.filter(|other| other != theme);
                let known: Vec<String> = known.map(|other| visible(&other)).collect();
                if is_new && !known.is_empty() {
                    let known = known.join(", ");
                    lines.push(format!("{theme} is a new theme. The others: {known}"));
                }
            }
        }
        lines.into_iter().for_each(|line| self.reply(line));
    }

    /// Give a goal another theme. An empty one takes it away.
    pub(super) fn change_theme(&mut self, id: &str, theme: &str) {
        let goal = self.goal(id);
        let old = goal.theme().unwrap_or_default().to_string();
        // Something that is no name is there all the same.
        let same = old == theme && goal.get("theme").is_null() == theme.is_empty();
        let has = |theme: &str| match theme {
            "" => "no theme".to_string(),
            theme => format!("the theme {theme}"),
        };
        if same {
            self.reply(format!("{id} has {} already", has(theme)));
        } else {
            self.update(id, |g| match theme {
                "" => g.del(&["theme"]),
                theme => g.set("theme", theme),
            });
            let or_none = |theme: &str| if theme.is_empty() { "none" } else { theme }.to_string();
            let (new, old) = (or_none(theme), or_none(&visible(&old)));
            self.log(format!("CHANGE {id}: theme {new} (before: {old})"));
            self.reply(format!("{id} has {} now", has(theme)));
        }
        // After the repair of a done one, nothing goes first any more.
        if !matches!(self.goal(id).status(), Status::Done { .. }) {
            self.reply_theme(id);
        }
    }
}

fn in_words(themes: &[&str]) -> String {
    match themes {
        [] => "nothing".into(),
        _ => themes.join(", "),
    }
}
