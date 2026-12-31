//! What can defer a decision. No disposition is an answer.
use super::{Card, Fit, is_name};
use crate::{Queue, Status, Time};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Move {
    Person,
    Deferred,
    ProposeClose,
    Unknown,
}

#[derive(Clone, Debug, Serialize)]
pub struct View {
    pub disposition: Move,
    pub reason: String,
    pub expires: Option<Time>,
}

#[derive(Debug)]
pub enum Until<'a> {
    Person,
    At(Time),
    Goal(&'a str),
    Question(&'a str),
    Pull {
        url: &'a str,
        event: &'a str,
        obsolete: bool,
    },
}

fn utc(s: &str) -> Option<Time> {
    if !s.is_ascii() || !matches!(s.len(), 10 | 20) {
        return None;
    }
    let n = |a, b| s.get(a..b)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    if !(1970..=9999).contains(&y) || !(1..=12).contains(&m) {
        return None;
    }
    let leaps = |y: i64| y / 4 - y / 100 + y / 400;
    let months = [
        31,
        28 + leaps(y) - leaps(y - 1),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let month = m as usize - 1;
    if !(1..=months[month]).contains(&d) {
        return None;
    }
    let days =
        (y - 1970) * 365 + leaps(y - 1) - leaps(1969) + months[..month].iter().sum::<i64>() + d - 1;
    let date = format!("{y}-{m:02}-{d:02}");
    if s == date {
        return Some(days * 86400);
    }
    let (h, min, sec) = (n(11, 13)?, n(14, 16)?, n(17, 19)?);
    (h < 24 && min < 60 && sec < 60 && s == format!("{date}T{h:02}:{min:02}:{sec:02}Z"))
        .then_some(days * 86400 + h * 3600 + min * 60 + sec)
}

pub fn parse(s: &str) -> Option<Until<'_>> {
    if s.len() > 512 || s.chars().any(char::is_control) {
        return None;
    }
    match s.split(' ').collect::<Vec<_>>().as_slice() {
        ["only", "the", "person", "can", "end", "this"] => Some(Until::Person),
        ["at", at] => utc(at).map(Until::At),
        ["goal", id, "done"] if is_name(id) => Some(Until::Goal(id)),
        ["card", name, "answered"] if is_name(name) => Some(Until::Question(name)),
        [
            "pr",
            url,
            event @ ("merged" | "closed" | "ready" | "answered"),
        ]
        | ["obsolete-if", "pr", url, event @ ("merged" | "closed")]
            if url.starts_with("https://") && url.bytes().all(|c| c.is_ascii_graphic()) =>
        {
            Some(Until::Pull {
                url,
                event,
                obsolete: s.starts_with("obsolete-if"),
            })
        }
        _ => None,
    }
}

impl super::Answer {
    pub const FOLLOW_UP: &'static str = "park_follow_up_v1";

    pub fn follow_up(&self) -> Option<&Value> {
        self.rest.get(Self::FOLLOW_UP)
    }
}

impl Card {
    pub fn has_park_report(&self) -> bool {
        self.answers.iter().any(|a| a.follow_up().is_some())
    }

    /// Only the most recent reply can change who should look at this park.
    pub fn park_report(&self) -> Option<&str> {
        let answer = self.answers.last()?;
        answer.taken_at?;
        let kept = answer.follow_up()?;
        let evidence = crate::card_times::clarification::Evidence::read(self)?;
        if kept["answer_ref"] != evidence.answer(self, self.answers.len() - 1)
            || self.goal.is_none()
            || self.to.is_some()
            || self.blocks()
            || self.rest.contains_key(super::login::KEY)
            || self.stop.as_ref()?.why != "park"
        {
            return None;
        }
        kept["report"].as_str().filter(|s| !s.trim().is_empty())
    }

    pub fn taken_here(&self, goal: &crate::Goal) -> bool {
        let Some(stop) = super::Stop::of(goal) else {
            return false;
        };
        stop.why == "park"
            && stop.since.is_some()
            && self.fit(Some(goal), None, None) == Fit::Now
            && self.answers.last().is_some_and(|answer| {
                answer.taken_at.is_some()
                    && answer.rest.get("taken_stop") == Some(&json!(stop))
                    && answer
                        .follow_up()
                        .is_none_or(|kept| kept["park"] == goal.park_identity())
            })
    }

    pub fn until(&self) -> Option<&str> {
        self.rest.get("until")?.as_str()
    }
    pub fn remote_url(&self) -> Option<&str> {
        match parse(self.until()?)? {
            Until::Pull { url, .. } => Some(url),
            _ => None,
        }
    }

    pub fn bind(
        &mut self,
        value: &str,
        queue: Option<&Queue>,
        cards: &[Card],
    ) -> Result<(), String> {
        let condition=parse(value).ok_or("invalid until condition. Use at YYYY-MM-DD, goal ID done, card NAME answered, a PR condition or only the person can end this")?;
        if self.text.wait_only == Some(true) && matches!(condition, Until::Person) {
            return Err("wait_only needs an external until condition".into());
        }
        if !matches!(condition, Until::Person)
            && (self.blocks()
                || self.to.is_some()
                || self.stop.as_ref().is_some_and(|s| s.why != "park"))
        {
            return Err("only an independent question or a park can be deferred".into());
        }
        let target = match condition {
            Until::Goal(id) => {
                if self.goal.as_deref() == Some(id) {
                    return Err("a goal cannot wait for itself".into());
                }
                queue
                    .and_then(|q| q.goal(id))
                    .and_then(|g| g.text("wait_id"))
                    .ok_or("no identifiable goal of that name here")?
            }
            Until::Question(name) => {
                let mut next = name;
                let mut seen = std::collections::BTreeSet::new();
                let mut target = None;
                loop {
                    if (self.goal.is_none() && next == self.name) || !seen.insert(next) {
                        return Err("a card cannot wait for itself".into());
                    }
                    let other = self.question(cards, next).ok_or("no such open card here")?;
                    target.get_or_insert(
                        other
                            .rest
                            .get("wait_id")
                            .and_then(Value::as_str)
                            .ok_or("cannot identify this card")?,
                    );
                    match other.until().and_then(parse) {
                        Some(Until::Question(n)) => next = n,
                        _ => break,
                    }
                }
                target.unwrap_or_default()
            }
            Until::Pull { obsolete, .. }
                if self.home.is_none() || (obsolete && self.goal.is_some()) =>
            {
                return Err(
                    "PR waits need a queue and only independent questions can become obsolete"
                        .into(),
                );
            }
            _ => "",
        };
        self.rest.insert("wait_target".into(), target.into());
        self.rest.insert("until".into(), value.into());
        self.rest.shift_remove("observation");
        self.rest.shift_remove("wait_scan");
        Ok(())
    }

    fn question<'a>(&self, cards: &'a [Card], name: &str) -> Option<&'a Card> {
        cards.iter().find(|c| {
            c.goal.is_none() && c.name == name && c.home == self.home && c.dir == self.dir
        })
    }

    pub fn view(
        &self,
        q: Option<&Queue>,
        cards: &[Card],
        now: Time,
        source: &str,
        interval: i64,
    ) -> Option<View> {
        use Move::*;
        let kept = self.park_report().is_some();
        if !self.answers.is_empty() && !kept {
            return None;
        }
        if let (Some(id), Some(queue)) = (&self.with, q)
            && queue.check_usable().is_ok()
            && self.fit(queue.goal(id), None, None) == Fit::Over
        {
            return None;
        }
        if let Some(id) = &self.goal {
            let goal = q?.goal(id)?;
            if (kept && (!self.taken_here(goal) || q?.check_usable().is_err()))
                || !matches!(goal.status(), Status::Park { ready_at: None, .. })
                || goal.has_errand()
                || goal.at_dialog().is_some()
                || goal.has_stuck_check()
                || goal.card_failure().is_some()
                || goal.question_failure().is_some()
                || goal.watchers_with_word().next().is_some()
                || goal.look_again().is_some()
                || self.fit(Some(goal), None, None) != Fit::Now
                || self.stop.as_ref()?.why != "park"
            {
                return None;
            }
        }
        if kept && !self.rest.contains_key("until") {
            return Some(View {
                disposition: Unknown,
                reason: "operator to identify the dependency".into(),
                expires: None,
            });
        }
        let raw = self.rest.get("until")?;
        let mut expires = None;
        let unknown = || View {
            disposition: Unknown,
            reason: "could not verify the wait".into(),
            expires: None,
        };
        let Some(value) = raw.as_str() else {
            return Some(unknown());
        };
        if self.to.is_some()
            || self.blocks()
            || self.home.is_some() && q.is_none_or(|q| q.check_usable().is_err())
        {
            return Some(unknown());
        }
        let target = self
            .rest
            .get("wait_target")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let disposition = match parse(value) {
            Some(Until::Person) => Person,
            Some(Until::At(at)) if now < at => {
                expires = Some(at);
                Deferred
            }
            Some(Until::At(_)) => Person,
            Some(Until::Goal(id)) => match q.and_then(|q| q.goal(id)) {
                Some(g)
                    if target.is_some()
                        && g.text("wait_id") == target
                        && self.goal.as_deref() != Some(id) =>
                {
                    match g.status() {
                        Status::Done { .. } => Person,
                        Status::Pending | Status::Running { .. } | Status::Launching => Deferred,
                        _ => Unknown,
                    }
                }
                _ => Unknown,
            },
            Some(Until::Question(name)) => match self.question(cards, name) {
                Some(c)
                    if target.is_some()
                        && c.rest.get("wait_id").and_then(Value::as_str) == target
                        && c != self =>
                {
                    if c.answers.is_empty() {
                        // Stored links may have changed independently since binding.
                        let mut check = self.clone();
                        if check.bind(value, q, cards).is_err() {
                            return Some(unknown());
                        }
                        Deferred
                    } else {
                        Person
                    }
                }
                _ => Unknown,
            },
            Some(Until::Pull {
                url,
                event,
                obsolete,
            }) => {
                let Some(o) = self.rest.get("observation") else {
                    return Some(unknown());
                };
                let Some(at) = o["at"].as_i64() else {
                    return Some(unknown());
                };
                let f = &o["fact"];
                if source.is_empty()
                    || o["source"] != source
                    || f["url"] != url
                    || !crate::follow::fresh(at, now, interval)
                {
                    return Some(unknown());
                }
                expires = Some(at.saturating_add(interval.saturating_mul(2).max(30)));
                match f["state"].as_str() {
                    Some(state @ ("closed" | "merged"))
                        if obsolete && event == state && self.goal.is_none() =>
                    {
                        ProposeClose
                    }
                    Some("closed" | "merged") => Person,
                    Some("open") if obsolete => Person,
                    Some("open") => match event {
                        "ready" => match f["draft"].as_bool() {
                            Some(true) => Deferred,
                            Some(false) => Person,
                            None => Unknown,
                        },
                        "answered" => match f["answered"].as_bool() {
                            Some(true) => Person,
                            Some(false) => Deferred,
                            None => Unknown,
                        },
                        _ => Deferred,
                    },
                    _ => Unknown,
                }
            }
            None => return Some(unknown()),
        };
        if matches!(parse(value), Some(Until::Goal(_) | Until::Question(_))) {
            expires = Some(now.saturating_add(interval.saturating_mul(2).max(30)));
        }
        let check = kept || self.text.wait_only == Some(true);
        let reason = match disposition {
            Deferred => format!("waiting for {value}"),
            Person if check => format!("operator to check the outcome ({value})"),
            Unknown if check => format!("operator to check the wait ({value})"),
            Person => format!("your decision ({value})"),
            ProposeClose => format!(
                "propose closing {}: {}",
                self.name,
                value.trim_start_matches("obsolete-if ")
            ),
            Unknown => format!("could not verify: {value}"),
        };
        Some(View {
            disposition,
            reason,
            expires,
        })
    }

    /// Store only changes and contiguous validity, never card or tracker text.
    pub fn sample(&mut self, at: Time, view: &View, queue: Option<&Queue>) {
        // A worker may have asked before its park. Only a sample at the
        // matching stop can tell history when that park began.
        if self.stop.as_ref().is_some_and(|s| s.request.is_some())
            && let Some(goal) = self.goal.as_deref().and_then(|id| queue?.goal(id))
            && matches!(goal.status(), Status::Park { .. })
            && self.fit(Some(goal), None, None) == Fit::Now
            && let Some(arrived) = goal.time("parked_at")
        {
            self.rest.insert("wait_park".into(), arrived.into());
        }
        let date = self.until().is_some_and(|v| v.starts_with("at "));
        let Some(lines) = self
            .rest
            .entry("wait_history".to_string())
            .or_insert_with(|| json!([]))
            .as_array_mut()
        else {
            return;
        };
        if let Some(last) = lines.last_mut()
            && last[3] == date
            && (!date || last[2] == json!(view.expires))
            && last[1] == json!(view.disposition)
            && last[0].as_i64().is_some_and(|start| start <= at)
            && last[2].as_i64().is_none_or(|end| end >= at)
        {
            last[2] = json!(view.expires);
        } else {
            lines.push(json!([at, view.disposition, view.expires, date]));
        }
    }
}
