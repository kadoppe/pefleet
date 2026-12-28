//! A worker can name one public, read-only page for the person at this park.
use super::Card;
use crate::{Goal, Status};

pub const KEY: &str = "login_page_v1";

pub struct Page<'a> {
    ipv6: bool,
    port: u16,
    path: &'a str,
}

impl<'a> Page<'a> {
    pub fn parse(url: &'a str) -> Option<Self> {
        if url.len() > 256 {
            return None;
        }
        let (ipv6, rest) = if let Some(rest) = url.strip_prefix("http://127.0.0.1:") {
            (false, rest)
        } else {
            (true, url.strip_prefix("http://[::1]:")?)
        };
        let (number, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let port = number.parse::<u16>().ok()?;
        if port == 0
            || number != port.to_string()
            || path.contains("//")
            || !path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_'))
        {
            return None;
        }
        Some(Self {
            ipv6,
            port,
            path: if path.is_empty() { "/" } else { path },
        })
    }

    pub fn ipv6(&self) -> bool {
        self.ipv6
    }
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn path(&self) -> &str {
        self.path
    }
}

impl Card {
    pub fn login_stop(&self, goal: &Goal) -> bool {
        self.name == goal.id()
            && self.goal.as_deref() == Some(goal.id())
            && self.worker == self.goal
            && self.to.is_none()
            && self.answers.is_empty()
            && self.rest.contains_key(KEY)
            && self
                .stop
                .as_ref()
                .is_some_and(|s| s.request.is_some() && s.holds_for(goal))
            && matches!(goal.status(), Status::Park { .. })
    }

    pub fn login_page(&self, goal: &Goal) -> Option<Page<'_>> {
        if !self.login_stop(goal)
            || !matches!(goal.status(), Status::Park { ready_at: None, .. })
            || goal.has_errand()
            || goal.has_stuck_check()
            || goal.at_dialog().is_some()
            || goal.look_again().is_some()
            || goal.permission_timeout()
            || goal.waits_for_reset().is_some()
            || !goal.pending_instructions().is_empty()
            || !goal.pending_feedback().is_empty()
            || !matches!(self.until(), None | Some("only the person can end this"))
        {
            return None;
        }
        Page::parse(self.rest.get(KEY)?.as_str()?)
    }
}
