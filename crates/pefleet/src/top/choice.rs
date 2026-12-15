//! What the person has chosen, and what is open over the view. This changes only with a key.

use crate::screen::{Grid, Key};

/// Goals that belong together, and for which there may be too little room
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Needs,
    Running,
    Waiting,
    Next,
    /// Waiting and next, which are one panel of the full view
    Queue,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Goal(String),
    /// `+3`, which stands for those that do not fit
    More(Part),
}

/// What is open over the view
#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    /// One part alone
    Part(Part),
    Goal(String),
    Help,
}

/// A goal can be in two places, and is chosen in both. The first one says where it comes.
pub fn once(choices: impl IntoIterator<Item = Choice>) -> Vec<Choice> {
    let mut once: Vec<Choice> = Vec::new();
    for choice in choices {
        if !once.contains(&choice) {
            once.push(choice);
        }
    }
    once
}

/// What is on the screen, and what can be chosen there, from the top to the bottom
pub struct Picture {
    pub grid: Grid,
    pub choices: Vec<Choice>,
}

#[derive(Default)]
pub struct Person {
    /// A name and not a place, because the goals move.
    pub chosen: Option<Choice>,
    /// Where the chosen one was. If it is gone, the next one is there.
    at: usize,
    pub pages: Vec<Page>,
}

impl Person {
    /// `choices` are those that the person sees.
    pub fn press(&mut self, key: Key, choices: &[Choice]) {
        let over_the_view = matches!(self.pages.last(), Some(Page::Goal(_) | Page::Help));
        match key {
            Key::Up | Key::Down if !over_the_view => self.step(key == Key::Down, choices),
            // What has gone from the view is not marked there, so nobody means it.
            Key::Enter | Key::NewLine if !over_the_view => {
                match self.chosen.clone().filter(|c| choices.contains(c)) {
                    Some(Choice::Goal(goal)) => self.pages.push(Page::Goal(goal)),
                    Some(Choice::More(part)) => {
                        (self.chosen, self.at) = (None, 0);
                        self.pages.push(Page::Part(part));
                    }
                    None => {}
                }
            }
            Key::Escape => match self.pages.pop() {
                // Back to where it was opened
                Some(Page::Part(part)) => self.chosen = Some(Choice::More(part)),
                Some(_) => {}
                None => self.chosen = None,
            },
            Key::Char('?') if self.pages.last() == Some(&Page::Help) => {
                self.pages.pop();
            }
            Key::Char('?') => self.pages.push(Page::Help),
            _ => {}
        }
    }

    /// The goal that the person means: the one that is open, or else the one that is chosen
    pub fn goal(&self, choices: &[Choice]) -> Option<&str> {
        match (self.pages.last(), &self.chosen) {
            (Some(Page::Goal(goal)), _) => Some(goal),
            (Some(Page::Help), _) => None,
            (_, Some(chosen @ Choice::Goal(goal))) if choices.contains(chosen) => Some(goal),
            _ => None,
        }
    }

    fn step(&mut self, down: bool, choices: &[Choice]) {
        let Some(last) = choices.len().checked_sub(1) else {
            return;
        };
        let here = choices
            .iter()
            .position(|choice| Some(choice) == self.chosen.as_ref());
        self.at = match here {
            Some(at) if down => last.min(at + 1),
            Some(at) => at.saturating_sub(1),
            None => last.min(self.at),
        };
        self.chosen = Some(choices[self.at].clone());
    }
}
