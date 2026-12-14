//! Being told to end. A signal only sets a flag here. Whoever waits for something looks at the flag, ends what it
//! waits for, and decides nothing from an answer that was cut off.

use std::io;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

const SIGNALS: [libc::c_int; 3] = [libc::SIGHUP, libc::SIGINT, libc::SIGTERM];

/// `pefleet stop` sends this right before SIGTERM, so that the daemon knows who tells it to end. It ends nothing by
/// itself, and a program that does not know it, such as an older daemon, ignores it.
const FROM_STOP: libc::c_int = libc::SIGURG;

static STOP: AtomicBool = AtomicBool::new(false);
static BY_STOP: AtomicBool = AtomicBool::new(false);
static SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn note(signal: libc::c_int) {
    SIGNAL.store(signal, Ordering::Relaxed);
    STOP.store(true, Ordering::Relaxed);
}

extern "C" fn note_stop(_: libc::c_int) {
    BY_STOP.store(true, Ordering::Relaxed);
}

extern "C" fn ignore(_: libc::c_int) {}

fn handle(signal: libc::c_int, handler: extern "C" fn(libc::c_int), flags: libc::c_int) -> Action {
    // SAFETY: sigaction is a plain C structure, for which all zeros is a valid value.
    let (mut new, mut old): (libc::sigaction, libc::sigaction) = unsafe { std::mem::zeroed() };
    new.sa_sigaction = handler as *const () as libc::sighandler_t;
    new.sa_flags = flags;
    // SAFETY: both pointers are valid for the time of the calls. The handlers only store to atomics, which is
    // allowed at any moment.
    unsafe {
        libc::sigemptyset(&mut new.sa_mask);
        libc::sigaction(signal, &new, &mut old);
    }
    Action { signal, old }
}

struct Action {
    signal: libc::c_int,
    old: libc::sigaction,
}

impl Action {
    fn restore(&self) {
        // SAFETY: `old` is what the system said about this signal before.
        unsafe { libc::sigaction(self.signal, &self.old, std::ptr::null_mut()) };
    }
}

/// From now on, the first signal sets the flag that this returns. A second one of the same kind ends pefleet at
/// once. What was ignored at the start stays ignored, as with `nohup`.
pub fn listen() -> &'static AtomicBool {
    handle(FROM_STOP, note_stop, libc::SA_RESTART);
    for signal in SIGNALS {
        listen_to(signal, libc::SA_RESTART | libc::SA_RESETHAND);
    }
    &STOP
}

/// For whoever has changed the terminal and must put it back in any case: also SIGQUIT sets the flag, and no signal ends
/// pefleet at once. Each one interrupts a call that waits, such as writing to a terminal that takes nothing.
pub fn listen_all() -> &'static AtomicBool {
    for signal in SIGNALS.into_iter().chain([libc::SIGQUIT]) {
        listen_to(signal, 0);
    }
    &STOP
}

fn listen_to(signal: libc::c_int, flags: libc::c_int) {
    let action = handle(signal, note, flags);
    if action.old.sa_sigaction == libc::SIG_IGN {
        action.restore();
    }
}

/// Do something, such as starting a thread, while this thread gets no signal that pefleet listens to. A thread that starts
/// meanwhile never gets one, so it goes to another, and interrupts what that one waits for.
pub fn without_signals<T>(work: impl FnOnce() -> T) -> T {
    // SAFETY: sigset_t is plain data, which sigemptyset fills in. All pointers are valid for the time of the calls.
    let before = unsafe {
        let (mut ours, mut before): (libc::sigset_t, libc::sigset_t) = std::mem::zeroed();
        libc::sigemptyset(&mut ours);
        for signal in SIGNALS.into_iter().chain([libc::SIGQUIT]) {
            libc::sigaddset(&mut ours, signal);
        }
        libc::pthread_sigmask(libc::SIG_BLOCK, &ours, &mut before);
        before
    };
    let result = work();
    // SAFETY: `before` is what the system said about this thread.
    unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, &before, std::ptr::null_mut()) };
    result
}

/// Tell the daemon to end, as `pefleet stop` does. A signal that arrives without the first one is from somebody else.
pub fn tell(pid: libc::pid_t) -> io::Result<()> {
    for signal in [FROM_STOP, libc::SIGTERM] {
        // SAFETY: kill touches no memory.
        if unsafe { libc::kill(pid, signal) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Is it `pefleet stop` that has told this process to end?
pub fn is_by_stop() -> bool {
    BY_STOP.load(Ordering::Relaxed)
}

/// What a shell reports for a program that the signal has ended
pub fn exit_code() -> i32 {
    128 + SIGNAL.load(Ordering::Relaxed)
}

/// As long as this exists, signals do nothing. Programs that are started meanwhile do not inherit that, because
/// a handler does not outlive `exec`.
pub struct Deaf(Vec<Action>);

impl Deaf {
    pub fn new() -> Deaf {
        Deaf::to(&SIGNALS)
    }

    /// Only to what Ctrl-C and Ctrl-\ send. They reach everything that belongs to the terminal, but mean the program that
    /// the person sees there.
    pub fn to_keys() -> Deaf {
        Deaf::to(&[libc::SIGINT, libc::SIGQUIT])
    }

    fn to(signals: &[libc::c_int]) -> Deaf {
        let deaf = signals.iter().map(|signal| {
            let action = handle(*signal, ignore, libc::SA_RESTART);
            if action.old.sa_sigaction == libc::SIG_IGN {
                action.restore();
            }
            action
        });
        Deaf(deaf.collect())
    }
}

impl Default for Deaf {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Deaf {
    fn drop(&mut self) {
        for action in &self.0 {
            action.restore();
        }
    }
}
