//! One complete public state object at a time. A slow queue cannot hold up the others.
use std::io::{self, Write};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use super::{Done, Engine, Settings, need_queue, now, other_queues, queues, state, told};
use serde_json::Value;

struct Feed {
    own: bool,
    visible: bool,
    first: Option<Settings>,
    updates: Receiver<Value>,
}

impl Feed {
    fn start(mut settings: Settings, own: bool, ask: &state::Ask) -> Result<Self, String> {
        // Read from the home we report even if the caller redirects a link
        // during the stream. Keep independent PEFLEET_QUEUE overrides.
        let original = settings.cwd.join(&settings.home);
        let home = queues::home_of(&settings).unwrap_or_else(|_| original.clone());
        if let Ok(relative) = settings.queue.strip_prefix(&original) {
            settings.queue = home.join(relative);
        }
        settings.kernel.goal_state = crate::files::goal_state_pattern(&home);
        settings.home = home;
        let (sender, updates) = mpsc::sync_channel(1);
        let first = Some(settings.clone());
        let (texts, span) = (ask.texts, ask.span);
        thread::Builder::new()
            .spawn(move || {
                let mut watcher = state::Watcher::new(settings, texts);
                loop {
                    let start = Instant::now();
                    if sender.send(watcher.look(span)).is_err() {
                        break;
                    }
                    thread::sleep(Duration::from_secs(1).saturating_sub(start.elapsed()));
                }
            })
            .map_err(|e| format!("cannot start a queue reader: {e}"))?;
        Ok(Self {
            own,
            visible: false,
            first,
            updates,
        })
    }

    fn next(&mut self, ask: &state::Ask, overdue: bool) -> Result<Option<Value>, String> {
        let object = match self.updates.try_recv() {
            Ok(object) => object,
            Err(TryRecvError::Disconnected) => return Err("a queue reader stopped".into()),
            Err(TryRecvError::Empty) => {
                let Some(settings) = self.first.as_ref().filter(|_| overdue) else {
                    return Ok(None);
                };
                state::object(
                    settings,
                    Err(&"no answer yet".into()),
                    &Default::default(),
                    None,
                    &mut state::Sessions::default(),
                    now(),
                    ask,
                )
            }
        };
        self.first = None;
        let visible = self.own || state::is_alive(&object);
        // Send the final idle sample once. Silence can also mean a slow disk.
        let send = visible || self.visible;
        self.visible = visible;
        Ok(send.then_some(object))
    }
}

/// A consumer can leave even while every reader is stuck or idle.
fn closed() -> bool {
    let mut output = libc::pollfd {
        fd: libc::STDOUT_FILENO,
        // macOS reports a closed reader only when we request write events.
        events: libc::POLLOUT,
        revents: 0,
    };
    // SAFETY: one writable descriptor record, valid throughout the call.
    let ready = unsafe { libc::poll(&mut output, 1, 0) };
    ready > 0 && output.revents & (libc::POLLHUP | libc::POLLERR) != 0
}

pub(super) fn run(engine: &Engine, ask: &state::Ask) -> Done {
    let own = need_queue(engine)
        .is_ok()
        .then(|| (engine.settings.clone(), true));
    let others = other_queues(engine).into_iter().map(|s| (s, false));
    let mut feeds = Vec::new();
    for (settings, local) in own.into_iter().chain(others) {
        feeds.push(Feed::start(settings, local, ask)?);
    }
    let start = Instant::now();
    let mut out = io::stdout().lock();
    while !feeds.is_empty() && !closed() {
        for feed in &mut feeds {
            if let Some(object) = feed.next(ask, start.elapsed() >= Duration::from_secs(3))?
                && let Err(error) = writeln!(out, "{object}").and_then(|_| out.flush())
            {
                if error.kind() == io::ErrorKind::BrokenPipe {
                    return Ok(());
                }
                return told(format!("cannot write state: {error}"));
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}
