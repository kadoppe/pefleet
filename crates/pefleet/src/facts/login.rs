//! One short, anonymous HEAD to a literal loopback address. No redirects or proxy.
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use pefleet_kernel::cards::login::Page;
use pefleet_kernel::{Goal, Queue};

use super::{Card, CardPlace, Cards, FoundCard, Settings, fit_of};
use crate::cards::id;

const LIMIT: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum ResultOfCheck {
    Answered,
    Silent,
    Invalid,
    Unchecked,
}

impl ResultOfCheck {
    pub fn failed(self) -> bool {
        matches!(self, Self::Silent | Self::Invalid)
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::Answered => "Page answered. Check the app before signing in.",
            Self::Silent => "Do not log in yet. No answer from the local page.",
            Self::Invalid => "Do not log in yet. The local page did not return HTTP 200.",
            Self::Unchecked => "Do not log in yet. Could not check the local page.",
        }
    }
}

fn head(page: &Page<'_>, end: Instant) -> io::Result<bool> {
    let left = || {
        end.checked_duration_since(Instant::now())
            .ok_or(io::ErrorKind::TimedOut)
    };
    let addr: SocketAddr = if page.ipv6() {
        (Ipv6Addr::LOCALHOST, page.port()).into()
    } else {
        (Ipv4Addr::LOCALHOST, page.port()).into()
    };
    let mut stream = TcpStream::connect_timeout(&addr, left()?)?;
    let request = format!(
        "HEAD {} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n",
        page.path()
    );
    let mut rest = request.as_bytes();
    while !rest.is_empty() {
        stream.set_write_timeout(Some(left()?))?;
        let n = stream.write(rest)?;
        if n == 0 {
            return Ok(false);
        }
        rest = &rest[n..];
    }
    let mut buf = [0; 8192];
    let mut used = 0;
    while used < buf.len() {
        stream.set_read_timeout(Some(left()?))?;
        let n = stream.read(&mut buf[used..])?;
        if n == 0 {
            return Ok(false);
        }
        used += n;
        if let Some(at) = buf[..used].windows(4).position(|s| s == b"\r\n\r\n") {
            let Ok(headers) = std::str::from_utf8(&buf[..at]) else {
                return Ok(false);
            };
            let mut lines = headers.split("\r\n");
            let status = lines.next().unwrap_or_default();
            return Ok(Instant::now() <= end
                && (status.starts_with("HTTP/1.1 200 ") || status.starts_with("HTTP/1.0 200 "))
                && !status.contains(char::is_control)
                && lines.all(|line| {
                    line.split_once(':').is_some_and(|(key, value)| {
                        !key.is_empty()
                            && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                            && !value.contains(|c: char| c.is_control() && c != '\t')
                    })
                }));
        }
    }
    Ok(false)
}

fn sample(page: &Page<'_>, end: Instant) -> ResultOfCheck {
    match head(page, end) {
        Ok(true) => ResultOfCheck::Answered,
        Ok(false) => ResultOfCheck::Invalid,
        Err(_) => ResultOfCheck::Silent,
    }
}

pub(crate) fn check(page: &Page<'_>) -> ResultOfCheck {
    sample(page, Instant::now() + LIMIT)
}

pub(crate) fn verified(settings: &Settings, goal: &Goal, card: &Card) -> bool {
    matches!(
        fit_of(settings, goal, Some(card.clone())),
        Ok(FoundCard::Fits)
    )
}

/// Only a live view retains a sample. Give the oldest sample the first turn.
#[derive(Default)]
pub(crate) struct Samples(BTreeMap<String, (Instant, ResultOfCheck)>);

impl Samples {
    pub fn scan(
        &mut self,
        settings: &Settings,
        queue: &Queue,
        cards: &Cards,
        all: &[Card],
        fits: impl Fn(&Goal, &Card) -> bool,
    ) -> BTreeMap<String, ResultOfCheck> {
        let mut result = BTreeMap::new();
        let Ok(place) = CardPlace::of(settings) else {
            return result;
        };
        let mut old = std::mem::take(&mut self.0);
        let mut pages = Vec::new();
        for card in all {
            if !place.has(card) {
                continue;
            }
            let Some(goal) = queue.goal(&card.name).filter(|g| card.login_stop(g)) else {
                continue;
            };
            result.insert(card.name.clone(), ResultOfCheck::Unchecked);
            if let Some(page) = card.login_page(goal)
                && fits(goal, card)
            {
                let key = id(card);
                pages.push((old.remove(&key), key, card, goal, page));
            }
        }
        pages.sort_by_key(|p| p.0.map(|s| s.0));
        let end = Instant::now() + Duration::from_secs(1);
        for (prior, key, card, goal, page) in pages {
            let observed =
                if let Some(last) = prior.filter(|s| s.0.elapsed() < Duration::from_secs(5)) {
                    last
                } else {
                    let now = Instant::now();
                    if now >= end {
                        continue;
                    }
                    let answer = sample(&page, end.min(now + LIMIT));
                    if cards.same(card).as_ref() != Some(card)
                        || !settings
                            .store()
                            .read()
                            .is_ok_and(|q| q.goal(goal.id()) == Some(goal))
                    {
                        continue;
                    }
                    (now, answer)
                };
            self.0.insert(key, observed);
            result.insert(card.name.clone(), observed.1);
        }
        result
    }
}
