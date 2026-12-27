//! Discovery is best effort. The durable watermark never outruns saved hints.
use super::*;
use rules::field;
use std::collections::BTreeSet;

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Scan {
    pub attempt: u64,
    pub complete: u64,
    pub gap: u64,
    pub error: String,
    pub blocked: usize,
    #[serde(skip)]
    window: Option<Window>,
}
struct Window {
    name: String,
    lower: u64,
    upper: u64,
    replies: bool,
    cursor: String,
    seen: BTreeSet<String>,
}
impl Listener {
    pub(super) fn clock(&self) -> u64 {
        if self.fixture {
            return local::load::<Value>(&self.dir.join("fixture.json"))
                .ok()
                .and_then(|v| v["now"].as_u64())
                .unwrap_or(1798001000);
        }
        now()
    }

    pub(super) fn discover(&self, state: &mut State) -> ResultOf<bool> {
        let mut ok = true;
        let mut channels: Vec<_> = self.config.channels.keys().collect();
        let n = channels.partition_point(|ch| *ch <= &state.last_search);
        channels.rotate_left(n);
        for channel in channels {
            if !self.active() {
                return Err("disabled");
            }
            let mut scan = state.scans.remove(channel).unwrap_or_default();
            let time = self.clock();
            let last = scan.complete.max(self.start);
            if scan.window.is_some() || scan.complete == 0 || time < last || time - last >= 300 {
                scan.attempt = time;
                if time < self.start && self.start - time == 1 {
                    state.scans.insert(channel.clone(), scan);
                    continue;
                }
                match self.advance(state, &mut scan, channel, last, time) {
                    Ok(true) => {
                        scan.error.clear();
                        state.last_search = channel.clone();
                    }
                    Ok(false) => scan.error = "scan.pending".into(),
                    Err(e) => {
                        if scan.gap == 0 {
                            scan.gap = last;
                        }
                        scan.error = if e == "access" { "scope.denied" } else { e }.into();
                        if e != "rate" && e != "unavailable" {
                            scan.window = None;
                        }
                        if matches!(e, "wrong installation" | "disabled") {
                            state.scans.insert(channel.clone(), scan);
                            return Err(e);
                        }
                        ok = false;
                    }
                }
            }
            state.scans.insert(channel.clone(), scan);
            self.store(state)?;
        }
        Ok(ok)
    }

    fn advance(
        &self,
        state: &mut State,
        scan: &mut Scan,
        ch: &str,
        last: u64,
        time: u64,
    ) -> ResultOf<bool> {
        if time < last {
            return Err("scan.partial");
        }
        let name = self.member(ch)?;
        let from = last.saturating_sub(1800).max(self.start);
        let lower = from.max(time.saturating_sub(86400));
        if lower > from && scan.gap == 0 {
            scan.gap = from;
        }
        let window = scan.window.get_or_insert_with(|| Window {
            name: name.clone(),
            lower,
            upper: time,
            replies: false,
            cursor: "*".into(),
            seen: BTreeSet::new(),
        });
        if window.name != name || time < window.upper || time - window.upper > 1800 {
            return Err("scan.partial");
        }

        let mut complete = false;
        for _ in 0..10 {
            if !self.active() {
                return Err("disabled");
            }
            let suffix = if window.replies { " is:thread" } else { "" };
            let fields = json!({
                "query":format!("in:#{name}{suffix}"),
                "after":window.lower.saturating_sub(86400),
                "count":100,"sort":"timestamp","sort_dir":"desc","cursor":window.cursor
            });
            let data = self.api("search.messages", fields)?;
            if self.member(ch)? != name {
                return Err("scan.partial");
            }
            let mut hints = BTreeMap::new();
            let rows = &data["messages"];
            let matches = rows["matches"].as_array().ok_or("scan.partial")?;
            let mut past = false;
            for hit in matches {
                match rules::hint(&self.config, ch, hit, window.lower, window.upper) {
                    Ok(s) => {
                        hints.insert(s.key(), s);
                    }
                    Err("source.invalid") => return Err("scan.partial"),
                    Err(reason) => {
                        *state.ignored.entry(format!("v2.{reason}")).or_default() += 1;
                        if reason == "source.outside"
                            && field(hit, "ts")[..10]
                                .parse::<u64>()
                                .is_ok_and(|n| n < window.lower)
                        {
                            past = true;
                        }
                    }
                }
            }
            for (key, s) in hints {
                state.pending.entry(key).or_insert(s);
            }
            let next = data["response_metadata"]["next_cursor"]
                .as_str()
                .or_else(|| rows["next_cursor"].as_str())
                .unwrap_or_default();
            if !past && !next.is_empty() {
                if next.len() > 2048
                    || !window.seen.insert(hash(&json!(next)))
                    || window.seen.len() > 1000
                {
                    return Err("scan.partial");
                }
                window.cursor = next.into();
                continue;
            }
            let paging = &rows["paging"];
            if !past
                && (paging["pages"].as_u64() > paging["page"].as_u64()
                    || (matches.len() >= 100 && data["response_metadata"]["next_cursor"].is_null()))
            {
                return Err("scan.partial");
            }
            if window.replies {
                complete = true;
                break;
            }
            window.replies = true;
            window.cursor = "*".into();
            window.seen.clear();
        }
        if complete {
            scan.complete = window.upper;
            scan.window = None;
        }
        Ok(complete)
    }
}
