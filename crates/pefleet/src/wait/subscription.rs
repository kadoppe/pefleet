//! A complete offer is on disk before any part of it reaches the host.
use super::{
    Delivery, Engine, Event, File, OURS, Offer, PAUSE, Position, Read, State, delivery, monitor,
    now, sleep,
};
use std::io;

pub(super) fn checkpoint(
    engine: &Engine,
    position: &Position,
    d: &mut Delivery,
) -> Result<(), String> {
    let _lock = engine.lock()?;
    if monitor::read(&engine.settings.home)? == State::Off {
        return Err("monitoring stopped".into());
    }
    d.scan = Some(now());
    delivery::save(engine, position, d)
}

pub(super) fn offer(
    engine: &Engine,
    committed: &Position,
    mut next: Position,
    mut d: Delivery,
    events: &[Event],
    bounded: bool,
) -> Result<(), String> {
    let mut bytes = [0; 16];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| e.to_string())?;
    let id = format!("{:032x}", u128::from_ne_bytes(bytes));
    next.version = Some(OURS.into());
    d.pending = Some(Offer {
        id,
        at: now(),
        next,
        events: events.iter().map(Event::json).collect(),
    });
    checkpoint(engine, committed, &mut d)?;
    send(engine, d.pending.as_ref().expect("just offered"), bounded)
}

pub(super) fn send(engine: &Engine, offer: &Offer, bounded: bool) -> Result<(), String> {
    let events = serde_json::to_string(&offer.events).map_err(|e| e.to_string())?;
    let line = format!("{{\"events\":{events},\"batch\":\"{}\"}}\n", offer.id);
    write_line(engine, &line, bounded)?;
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

fn write_line(engine: &Engine, line: &str, bounded: bool) -> Result<(), String> {
    let mut bytes = line.as_bytes();
    while !bytes.is_empty() {
        if !writable(engine, 500)? {
            if bounded || monitor::read(&engine.settings.home)? == State::Off {
                return Err("queue listener output stalled".into());
            }
            continue;
        }
        // One writer on a dedicated pipe. Keep each write within the POSIX minimum PIPE_BUF.
        let size = bytes.len().min(512);
        // SAFETY: the slice contains at least size initialized bytes and remains live.
        let written = unsafe { libc::write(libc::STDOUT_FILENO, bytes.as_ptr().cast(), size) };
        if written <= 0 {
            return Err(format!(
                "cannot deliver queue events: {}",
                io::Error::last_os_error()
            ));
        }
        bytes = &bytes[written as usize..];
    }
    Ok(())
}
