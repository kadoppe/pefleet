//! A frozen comparison, its confirmation and the per-question results.
use super::super::full::{BG, GREEN, INK, MID};
use super::super::object::list;
use super::super::rows::flow;
use super::{Key, text_of};
use crate::screen::{Grid, Style};
use serde_json::Value;

#[derive(Default)]
pub struct Selection {
    choices: Value,
    marked: Vec<bool>,
    at: usize,
    preview: bool,
    report: Option<String>,
    top: usize,
    last: usize,
    page: usize,
}

pub enum Action {
    Stay,
    Cancel,
    Preview,
    Confirm(Value),
}

impl Selection {
    pub fn new(choices: Value) -> Self {
        Self {
            marked: vec![false; list(&choices, "rows").len()],
            choices,
            ..Self::default()
        }
    }

    pub fn finish(&mut self, report: String) {
        self.report = Some(report);
        self.top = 0;
        self.marked.fill(false);
    }

    pub fn refresh(&mut self, entries: &super::entries::Entries) {
        if self.report.is_none()
            && list(&self.choices, "rows").iter().any(|r| {
                !entries
                    .each()
                    .any(|e| e.value["card"] == r["card"] && e.value["selectable"] == true)
            })
        {
            self.finish("Nothing recorded. A card changed. Read the proposals again.".into());
        }
    }

    pub fn press(&mut self, key: Key, may_send: bool) -> Action {
        match key {
            Key::Escape => return Action::Cancel,
            Key::Char('j') | Key::Down if !self.preview && self.report.is_none() => {
                self.at = (self.at + 1).min(self.marked.len() - 1)
            }
            Key::Char('k') | Key::Up if !self.preview && self.report.is_none() => {
                self.at = self.at.saturating_sub(1)
            }
            Key::Char('x') if !self.preview && self.report.is_none() => {
                self.marked[self.at] ^= true
            }
            Key::Enter if !self.preview && self.report.is_none() && self.marked.contains(&true) => {
                self.preview = true;
                self.top = 0;
                return Action::Preview;
            }
            Key::Backspace if self.report.is_none() => {
                self.preview = false;
                self.top = 0;
            }
            Key::Char('y')
                if self.preview && self.report.is_none() && self.top == self.last && may_send =>
            {
                let mut chosen = self.choices.clone();
                let rows = list(&chosen, "rows")
                    .iter()
                    .zip(&self.marked)
                    .filter(|(_, yes)| **yes)
                    .map(|(r, _)| r.clone())
                    .collect();
                chosen["rows"] = Value::Array(rows);
                return Action::Confirm(chosen);
            }
            Key::Char('G') => self.top = self.last,
            Key::Char('g') => self.top = 0,
            Key::Char(' ') => self.top = (self.top + self.page).min(self.last),
            Key::Char('b') => self.top = self.top.saturating_sub(self.page),
            Key::Down | Key::Char('j') => self.top = (self.top + 1).min(self.last),
            Key::Up | Key::Char('k') => self.top = self.top.saturating_sub(1),
            _ => {}
        }
        Action::Stay
    }

    pub fn draw(&mut self, (width, height): (usize, usize), sandbox: bool) -> Grid {
        let mut grid = Grid::new(width, height, BG);
        let room = width - 3;
        let rows = list(&self.choices, "rows");
        let count = self.marked.iter().filter(|x| **x).count();
        let title = if self.report.is_some() {
            "Submission report".into()
        } else {
            format!("{count} of {} selected", rows.len())
        };
        let prefix = if sandbox { "SANDBOX  " } else { "" };
        grid.put(1, 0, &format!("{prefix}{title}"), Style::bold(GREEN));
        let mut lines = vec![];
        let mut focus = 0;
        if let Some(report) = &self.report {
            lines.extend(flow(report, room));
        } else {
            let card = &rows[0]["card"];
            lines.extend(flow(
                &format!(
                    "{} · {}\n{} @ {}",
                    text_of(card, "home"),
                    text_of(card, "with"),
                    text_of(&self.choices["pr"], "url"),
                    text_of(&self.choices, "commit")
                ),
                room,
            ));
            if self.preview {
                lines.extend(flow("The worker will commit and push after all answers or 10 minutes since the last one. Other answers may share this errand.\npefleet posts each reply with your login, agent attribution, commit and hidden marker, adds 👀 and may ask for another review.",room));
            }
            for (i, row) in rows.iter().enumerate() {
                if self.preview && !self.marked[i] {
                    continue;
                }
                if i == self.at {
                    focus = lines.len();
                }
                let mark = if self.marked[i] { "[x]" } else { "[ ]" };
                let cursor = if !self.preview && i == self.at {
                    ">"
                } else {
                    " "
                };
                let thread = &row["thread"];
                let heading = format!(
                    "{cursor}{mark} {} · {} · {} {}",
                    text_of(row, "name"),
                    text_of(thread, "id"),
                    text_of(thread, "path"),
                    text_of(thread, "url")
                );
                lines.extend(flow(&heading, room));
                if self.preview {
                    lines.extend(
                        flow(text_of(&row["card"], "about"), room - 2)
                            .into_iter()
                            .map(|line| format!("│ {line}")),
                    );
                }
                lines.extend(flow(&format!("Change: {}", text_of(row, "change")), room));
                if self.preview {
                    lines.extend(flow(&format!("Reason: {}\nUncertainty: {}\nMay ask eligible reviewers among {} again.",
                        text_of(row,"why"),text_of(&row["card"],"unsure"),text_of(row,"people")),room));
                    lines.push("Reply".into());
                    lines.extend(
                        flow(text_of(row, "reply"), room - 2)
                            .into_iter()
                            .map(|line| format!("> {line}")),
                    );
                    lines.push(String::new());
                }
            }
            if self.preview {
                lines.push("End of selected fixes".into());
                lines.extend(flow(
                    "Confirm to request these changes, push and post the replies with your login.",
                    room,
                ));
            }
        }
        self.page = height - 3;
        self.last = lines.len().saturating_sub(self.page);
        if !self.preview
            && self.report.is_none()
            && (focus < self.top || focus >= self.top + self.page)
        {
            self.top = focus;
        }
        self.top = self.top.min(self.last);
        for (i, line) in lines.iter().skip(self.top).take(self.page).enumerate() {
            grid.put(1, i + 1, line, INK);
        }
        let keys = if self.report.is_some() {
            "esc return"
        } else if !self.preview {
            "x select   enter preview   esc cancel"
        } else if self.top == self.last {
            "y confirm   ⌫ edit   esc cancel"
        } else {
            "space more   ⌫ edit   esc cancel"
        };
        grid.put(
            1,
            height - 2,
            &format!(
                "{}/{}  j/k move  space/b page",
                self.top + self.page.min(lines.len()),
                lines.len()
            ),
            MID,
        );
        grid.put(1, height - 1, keys, Style::bold(GREEN));
        grid
    }
}
