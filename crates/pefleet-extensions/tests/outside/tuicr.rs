//! The person has a terminal of their own. Only the extension's two pipes reach pefleet.
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::FromRawFd;
use std::os::unix::{fs::symlink, process::CommandExt};
use std::process::Stdio;
use std::ptr::null_mut;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::scene::{Goal, Said, root};

const EXPORT: &str = "## Local tuicr Comments\n\n1. `one.txt:2-3` - Check this\n   second line\n2. `one.txt:~7` - Why remove it?\n";

fn terminal() -> (File, File) {
    static ONE: Mutex<()> = Mutex::new(());
    let _lock = ONE.lock().unwrap();
    let (mut a, mut b) = (-1, -1);
    // SAFETY: openpty accepts null optional arguments and gives us both descriptors on success.
    unsafe {
        assert_eq!(
            libc::openpty(&mut a, &mut b, null_mut(), null_mut(), null_mut()),
            0
        );
        for fd in [a, b] {
            assert_eq!(libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC), 0);
        }
        assert_eq!(libc::fcntl(a, libc::F_SETFL, libc::O_NONBLOCK), 0);
        (File::from_raw_fd(a), File::from_raw_fd(b))
    }
}

fn review(mode: &str, reply: &str) -> Said {
    let g = Goal::new();
    let to = g.tip("pefleet/a^");
    let range = format!("{}..{to}", g.base());
    symlink(root().join("tests/fake-tuicr"), g.path("bin/tuicr")).unwrap();
    let banner = match mode {
        "staged" => "Reviewing staged changes".to_string(),
        "other" => format!("Reviewing commit: {}", &g.tip("pefleet/a")[..7]),
        _ => format!("Reviewing commit: {}", &to[..7]),
    };
    fs::write(g.path("stub/export"), format!("{banner}\n\n{EXPORT}")).unwrap();
    let (mut keys, tty) = terminal();
    let mut cmd = g.command("extensions", "review/tuicr");
    cmd.env("PATH", format!("{}:/usr/bin:/bin", g.path("bin").display()))
        .env("MODE", mode)
        .env("PEFLEET_SHOW_FROM", g.base())
        .env("PEFLEET_SHOW_TO", to)
        .env(
            "PEFLEET_SHOW_FILES",
            if mode == "files" { "one.txt" } else { "" },
        )
        .stdin(tty)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: only system calls on the child's own session and terminal before exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn().unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    let mut screen = String::new();
    let mut answered = false;
    while child.try_wait().unwrap().is_none() {
        let mut buf = [0; 4096];
        if let Ok(n) = keys.read(&mut buf) {
            screen.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
        if !answered && mode == "wait" && screen.contains("running") {
            // SAFETY: the adapter is our unreaped child.
            unsafe {
                libc::kill(child.id() as _, libc::SIGTERM);
            }
            answered = true;
        } else if !answered && screen.contains("to confirm") {
            writeln!(keys, "{reply}").unwrap();
            answered = true;
        }
        if Instant::now() > until {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{mode}: {screen}");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let said = Said::of_child(child);
    if !matches!(mode, "send" | "empty" | "wait") {
        assert!(!answered, "unexpected confirmation for {mode}");
    }
    if mode == "files" {
        assert!(!g.path("stub/args").exists());
    } else {
        assert_eq!(
            fs::read_to_string(g.path("stub/where")).unwrap().trim(),
            g.worktree().to_str().unwrap()
        );
        assert_eq!(
            fs::read_to_string(g.path("stub/args")).unwrap(),
            format!("--no-update-check\n--stdout\n-r\n{range}\n")
        );
    }
    if mode == "send" {
        assert!(screen.replace('\r', "").contains(EXPORT), "{screen}");
        assert!(screen.contains(&range));
    }
    if mode == "wait" {
        let pid = fs::read_to_string(g.path("stub/pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // SAFETY: signal zero checks existence and sends no signal.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    }
    assert!(!said.err.contains("private"));
    said
}

#[test]
fn sends_only_the_confirmed_export_for_the_requested_range() {
    let wrapper = fs::read_to_string(root().join("extensions/review/tuicr")).unwrap();
    assert!(wrapper.contains("# pefleet-review: terminal"));
    assert_eq!(
        review("send", "send")
            .answers(10, "one.txt:2-3")
            .out
            .split_once("\n\n")
            .unwrap()
            .1,
        EXPORT
    );
}

#[test]
fn finishing_without_comments_needs_confirmation() {
    assert_eq!(review("empty", "finish").answers(0, "").out, "");
    review("empty", "").answers(1, "cancel");
}

#[test]
fn cancellation_discards_the_export_and_interrupts_reap_the_child() {
    review("send", "").answers(1, "cancel");
    review("wait", "").answers(1, "cancel");
}

#[test]
fn no_feedback_from_a_failed_or_incomplete_review() {
    for mode in ["files", "missing", "bad", "quit", "malformed", "fail"] {
        review(mode, "send").answers(1, "tuicr");
    }
}

#[test]
fn switching_targets_cannot_send_comments_for_another_change() {
    for mode in ["staged", "other"] {
        review(mode, "send").answers(1, "tuicr");
    }
}
