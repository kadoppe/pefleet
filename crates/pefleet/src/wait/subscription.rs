//! A complete offer is on disk before any part of it reaches the host.
use super::{
    Delivery, Engine, Event, File, Mode, OURS, Offer, PAUSE, Position, Read, State, delivery,
    monitor, now, sleep,
};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::FileTypeExt;

fn original(engine: &Engine, mode: Mode) -> Result<(), String> {
    if let Mode::Foreground(epoch) = mode
        && monitor::wake::recovery::foreground(engine)? != Some(format!("{epoch:032x}"))
    {
        return Err("Original operator binding changed".into());
    }
    Ok(())
}

pub(super) fn checkpoint(
    engine: &Engine,
    position: &Position,
    d: &mut Delivery,
    mode: Mode,
) -> Result<(), String> {
    let reader = d
        .pending
        .as_ref()
        .map(|_| delivery::Reader::observe(&engine.settings.home));
    let _lock = engine.lock()?;
    original(engine, mode)?;
    if let Mode::Bound(run) | Mode::Continuous(run) = mode {
        monitor::wake::check(engine, run)?;
        if matches!(mode, Mode::Continuous(_)) && d.pending.is_none() {
            monitor::wake::checkpoint(engine, run)?;
        }
    }
    if monitor::read(&engine.settings.home)? == State::Off {
        return Err("monitoring stopped".into());
    }
    d.scan = Some(now());
    delivery::save_checked(engine, position, d, reader.as_ref())
}

pub(super) fn offer(
    engine: &Engine,
    committed: &Position,
    mut next: Position,
    mut d: Delivery,
    events: &[Event],
    bounded: bool,
    mode: Mode,
) -> Result<(), String> {
    let mut bytes = [0; 16];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| e.to_string())?;
    let id = format!("{:032x}", u128::from_ne_bytes(bytes));
    let mut batch = events.to_vec();
    if let Mode::Continuous(run) = mode {
        // One fixed gathering window. Nothing is committed until finish.
        sleep(std::time::Duration::from_secs(2));
        monitor::wake::check(engine, run)?;
        let entries = super::entries(&next.lines(&engine.settings.log)?);
        let (news, _) = next.news(&entries, None);
        batch.extend(
            news.into_iter()
                .map(|event| super::with_answer(engine, event)),
        );
        let cards = super::Cards::of(engine.settings.given.as_ref())?;
        let place = super::Place::of(&engine.settings)?;
        batch.extend(next.answers(
            engine,
            &cards,
            &place,
            engine.asker().as_deref(),
            true,
            &monitor::wake::revisions(engine)?,
        ));
        let queue = engine.store.read()?;
        next.conditions(engine, &queue, &mut batch, false);
        next.results(&queue, true, &mut batch)?;
    }
    next.version = Some(OURS.into());
    // A newly deferred gate or park can disappear during the gathering window.
    // An empty pending offer would be unreadable even on the next invocation.
    if batch.is_empty() {
        return checkpoint(engine, &next, &mut d, mode);
    }
    d.pending = Some(Offer {
        id,
        at: now(),
        next,
        events: batch.iter().map(Event::json).collect(),
    });
    checkpoint(engine, committed, &mut d, mode)?;
    send(
        engine,
        d.pending.as_ref().expect("just offered"),
        bounded,
        mode,
    )
}

pub(super) fn send(
    engine: &Engine,
    offer: &Offer,
    bounded: bool,
    mode: Mode,
) -> Result<(), String> {
    // A host may truncate a long notification. Keep queue text out of
    // the wakeup and let the operator fetch the complete offer separately.
    if let Mode::Bound(run) | Mode::Continuous(run) = mode {
        loop {
            connected(engine)?;
            if matches!(mode, Mode::Continuous(_)) {
                monitor::wake::overdue(engine)?;
            }
            // Only a finite native watch can emit again for preview changes.
            // Continuous recipients see later work when they collect.
            let keys = if matches!(mode, Mode::Continuous(_)) {
                Vec::new()
            } else {
                super::preview(engine, offer)?.1
            };
            if let Some(line) = monitor::wake::offer(engine, run, &offer.id, &keys)? {
                monitor::wake::check(engine, run)?;
                write_line(engine, &line, true, Some(&offer.id))?;
            }
            let d = delivery::load(&engine.settings.home)?.1;
            if d.pending.is_none() {
                let info = monitor::wake::inspect(engine)?;
                if d.collected.is_some_and(|r| r.id == offer.id) && info["confirmed"] == offer.id {
                    // Do not publish B between the receipt and turn completion of A.
                    if matches!(mode, Mode::Continuous(_)) && info["phase"] == "accepted" {
                        sleep(PAUSE);
                        continue;
                    }
                    return Ok(());
                }
                return Err("Receipt outside the bound conversation".into());
            }
            sleep(PAUSE);
        }
    }
    let line = if mode == Mode::Watch {
        format!("pefleet batch {}\n", offer.id)
    } else {
        let events = serde_json::to_string(&offer.events).map_err(|e| e.to_string())?;
        format!("{{\"events\":{events},\"batch\":\"{}\"}}\n", offer.id)
    };
    original(engine, mode)?;
    write_line(engine, &line, bounded, Some(&offer.id))?;
    if bounded {
        return Ok(());
    }
    loop {
        sleep(PAUSE);
        connected(engine)?;
        let home = &engine.settings.home;
        if monitor::read(home)? == State::Off {
            break;
        }
        let (_, d) = delivery::load(home)?;
        if d.pending.is_none() {
            if !d.collected.is_some_and(|r| r.id == offer.id) {
                return Err("missing receipt for pending batch".into());
            }
            break;
        }
    }
    Ok(())
}

pub(super) fn timeout(engine: &Engine, event: &Event) -> Result<(), String> {
    write_line(
        engine,
        &format!("{{\"events\":[{}],\"batch\":null}}\n", event.json()),
        true,
        None,
    )
}

pub(super) fn connected(engine: &Engine) -> Result<(), String> {
    writable(engine, 0).map(|_| ())
}

fn writable(engine: &Engine, timeout: i32) -> Result<bool, String> {
    if engine.is_over() {
        return Err("queue listener stopped".into());
    }
    let mut fd = libc::pollfd {
        fd: libc::STDOUT_FILENO,
        events: libc::POLLOUT,
        revents: 0,
    };
    // SAFETY: fd is a single live pollfd for the duration of this call.
    if unsafe { libc::poll(&mut fd, 1, timeout) } < 0 {
        return Err(io::Error::last_os_error().to_string());
    }
    if fd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
        return Err("queue listener output disconnected".into());
    }
    Ok(fd.revents & libc::POLLOUT != 0)
}

/// A subscription owns the write end of its pipe. Do not change a terminal's flags.
fn output() -> io::Result<File> {
    let file = File::from(io::stdout().as_fd().try_clone_to_owned()?);
    if file.metadata()?.file_type().is_fifo() {
        // SAFETY: stdout is open, F_GETFL has no argument and F_SETFL takes an integer.
        unsafe {
            let flags = libc::fcntl(libc::STDOUT_FILENO, libc::F_GETFL);
            if flags < 0
                || libc::fcntl(libc::STDOUT_FILENO, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0
            {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(file)
}

fn write_line(engine: &Engine, line: &str, bounded: bool, id: Option<&str>) -> Result<(), String> {
    let error = |e: io::Error| format!("cannot deliver queue events: {e}");
    let mut out = output().map_err(error)?;
    let mut bytes = line.as_bytes();
    let home = &engine.settings.home;
    while !bytes.is_empty() {
        if writable(engine, 500)? {
            match out.write(bytes) {
                Ok(0) => return Err("queue listener output closed".into()),
                Ok(count) => {
                    bytes = &bytes[count..];
                    continue;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(error(e)),
            }
        }
        if bounded || monitor::read(home)? == State::Off {
            return Err("queue listener output stalled".into());
        }
        // A recipient can still confirm the original while its replay is blocked.
        // End this stream rather than appending another batch to a partial line.
        if delivery::load(home)?
            .1
            .pending
            .as_ref()
            .map(|p| p.id.as_str())
            != id
        {
            return Err("batch changed during replay. Reconnect the queue listener".into());
        }
    }
    Ok(())
}
