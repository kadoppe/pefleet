//! Themes: a goal can have one, which is only a name. The focus is the list of those whose goals go first, in this order.
//! `line.rs` says what that means for the line.

use serde::Serialize;

use crate::json::items;
use crate::problems::is_theme;
use crate::queue::{Goal, Queue};
use crate::status::Status;
use crate::text::visible;

/// The key of the queue, if it has one
const KEY: &str = "focus";

/// The open goals with one theme, or of those without any. The last three add up to `open`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ThemeGoals {
    /// None for the goals without a theme
    pub theme: Option<String>,
    /// Its place in the focus, from 1 on
    pub place: Option<usize>,
    pub open: usize,
    pub not_started: usize,
    pub under_way: usize,
    /// Those that go on only after a person has acted, whether or not they have started
    pub for_a_person: usize,
}

impl Goal {
    pub fn theme(&self) -> Option<&str> {
        self.text("theme")
    }
}

impl Queue {
    /// The themes whose goals go first, the first one first. None if the key cannot be read: only the order of goals
    /// depends on it, so that stops nothing.
    pub fn focus(&self) -> Vec<&str> {
        match self.check_focus() {
            Ok(()) => items(self.top(KEY))
                .iter()
                .filter_map(|v| v.as_str())
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    /// Can the focus be read? If not, there is none, and everything goes on in the order of the queue.
    pub fn check_focus(&self) -> Result<(), String> {
        let value = self.top(KEY);
        if value.is_null() {
            return Ok(());
        }
        let names: Option<Vec<&str>> = value
            .as_array()
            .and_then(|names| names.iter().map(|name| name.as_str()).collect());
        let wrong = match names {
            None => Err("not an array of strings".to_string()),
            Some(names) => check_names(&names),
        };
        wrong.map_err(|why| format!("cannot read queue.json: focus: {why}"))
    }

    /// Without any, the queue gets no key for them.
    pub(crate) fn set_focus(&mut self, themes: &[String]) {
        self.set_top(KEY, (!themes.is_empty()).then(|| themes.into()));
    }

    /// Where the theme of a goal is in the focus, for the line. All that are not in there come after those that are. An
    /// urgent goal is in front of every theme, and among those, only the place in the queue counts.
    pub(crate) fn focus_place(&self, goal: &Goal) -> usize {
        let focus = self.focus();
        match self.place_in_focus(goal) {
            _ if goal.is_urgent() => 0,
            Some(place) => place - 1,
            None => focus.len(),
        }
    }

    /// The place of the theme of a goal in the focus, from 1 on, for people. None if it is not in there
    pub fn place_in_focus(&self, goal: &Goal) -> Option<usize> {
        let theme = goal.theme()?;
        let place = self.focus().iter().position(|name| *name == theme)?;
        Some(place + 1)
    }

    /// The themes that the focus or a goal names, and what their goals are doing: first those in focus, in its order, then
    /// the others, in the order in which they come up in the queue. The goals without a theme are the last entry, if
    /// there are any.
    pub fn themes(&self) -> Vec<ThemeGoals> {
        let focus = self.focus().into_iter().enumerate();
        let mut all: Vec<ThemeGoals> = focus
            .map(|(i, theme)| ThemeGoals {
                theme: Some(theme.into()),
                place: Some(i + 1),
                ..ThemeGoals::default()
            })
            .collect();
        let mut without = None;
        for goal in self.goals() {
            let entry = match goal.theme() {
                None => without.get_or_insert_with(ThemeGoals::default),
                Some(theme) => {
                    let known = |entry: &ThemeGoals| entry.theme.as_deref() == Some(theme);
                    let at = all.iter().position(known).unwrap_or_else(|| {
                        all.push(ThemeGoals {
                            theme: Some(theme.into()),
                            ..ThemeGoals::default()
                        });
                        all.len() - 1
                    });
                    &mut all[at]
                }
            };
            let kind = match goal.status() {
                Status::Done { .. } => continue,
                _ if goal.needs_a_person() || goal.for_person().is_some() => {
                    &mut entry.for_a_person
                }
                Status::Pending => &mut entry.not_started,
                _ => &mut entry.under_way,
            };
            *kind += 1;
            entry.open += 1;
        }
        all.extend(without);
        all
    }
}

/// Is each of these a name for a theme, and there only once?
pub(crate) fn check_names(names: &[&str]) -> Result<(), String> {
    for (i, name) in names.iter().enumerate() {
        if !is_theme(name) {
            return Err(format!("malformed theme: {}", visible(name)));
        }
        if names[..i].contains(name) {
            return Err(format!("{name} is named twice"));
        }
    }
    Ok(())
}
