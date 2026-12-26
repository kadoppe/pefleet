//! One complete public state object at a time. A slow queue cannot hold up the others.
use std::io;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use super::{
    Done, Engine, Failure, Owner, Settings, need_queue, other_queues, queues, screen, state, stop,
    told,
};
use serde_json::{Value, json};

struct Feed {
    own: bool,
    hidden: bool,
    identity: Value,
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
        let identity =
            json!({"home":settings.home.to_string_lossy(),"name":settings.project_name()});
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
            hidden: false,
            identity,
            updates,
        })
    }

    fn next(&mut self) -> Result<Option<Value>, String> {
        let object = match self.updates.try_recv() {
            Ok(object) => object,
            Err(TryRecvError::Disconnected) => return Err("a queue reader stopped".into()),
            Err(TryRecvError::Empty) => return Ok(None),
        };
        if self.own || state::is_alive(&object) {
            self.hidden = false;
            Ok(Some(object))
        } else if self.hidden {
            Ok(None)
        } else {
            self.hidden = true;
            Ok(Some(json!({"stream":"hide","home":self.identity["home"]})))
        }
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

pub(super) fn run(engine: &Engine, ask: &state::Ask, all: bool) -> Done {
    let mut sources = Vec::new();
    match need_queue(engine) {
        Ok(()) => sources.push((engine.settings.clone(), true)),
        Err(error) if !all => return Err(error),
        Err(_) => {}
    }
    if all {
        for settings in other_queues(engine) {
            sources.push((settings, false));
        }
    }
    if sources.is_empty() {
        return told("no queue is known");
    }
    // A reader may still be asking git about a deferred card on exit.
    let questions = Owner::new();
    let stop = stop::listen_all();
    let mut feeds = Vec::new();
    for (mut settings, own) in sources {
        settings.git_calls = Some(questions.calls.clone());
        settings.stop = Some(stop);
        feeds.push(stop::without_signals(|| Feed::start(settings, own, ask))?);
    }
    // Unbuffered, interruptible even if the consumer stops reading.
    let send = |record: &Value| match screen::send(
        libc::STDOUT_FILENO,
        &format!("{record}\n"),
        Some(stop),
    ) {
        Ok(()) => Ok(true),
        Err(_) if stop.load(Ordering::Relaxed) => Err(Failure::Exit(stop::exit_code())),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(false),
        Err(error) => told(format!("cannot write state: {error}")),
    };
    if all {
        let queues: Vec<_> = feeds.iter().map(|feed| &feed.identity).collect();
        if !send(&json!({"stream":"queues","queues":queues}))? {
            return Ok(());
        }
    }
    while !closed() {
        if stop.load(Ordering::Relaxed) {
            return Err(Failure::Exit(stop::exit_code()));
        }
        for feed in &mut feeds {
            if let Some(object) = feed.next()?
                && !send(&object)?
            {
                return Ok(());
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}
