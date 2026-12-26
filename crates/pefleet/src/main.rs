// The same as in lib.rs, because this is a crate of its own
#![cfg_attr(not(test), warn(clippy::unwrap_used))]

use std::ffi::OsString;
use std::io::Read;
use std::process::ExitCode;

use pefleet::commands::{self, need_nothing};
use pefleet::daemon;
use pefleet::drivers::reports;
use pefleet::engine::{Failure, complain, say};
use pefleet::sandbox::Sandbox;
use pefleet::scratch;
use pefleet::settings::{self, Given, Stop};

fn main() -> ExitCode {
    // The hook of a worker comes before everything else. Nobody reads what it says, its directory may be gone, and it
    // must not cost time.
    let words: Vec<_> = std::env::args_os().skip(1).take(3).collect();
    if let [word, file] = &words[..]
        && word == "worker-event"
    {
        let mut input = Vec::new();
        if std::io::stdin().read_to_end(&mut input).is_ok() {
            reports::record(file, &input);
        }
        return ExitCode::SUCCESS;
    }
    let mut given = match Given::of_this_process() {
        Ok(given) => given,
        Err(why) => return fail(Failure::Told(why)),
    };
    // This and the help come before the settings, so that they also work with a broken pefleet.conf.
    if given
        .arguments
        .first()
        .is_some_and(|word| word == "--version")
    {
        if let Err(failure) = need_nothing("--version", given.arguments.len() - 1) {
            return fail(failure);
        }
        say(concat!("pefleet ", env!("CARGO_PKG_VERSION")));
        return ExitCode::SUCCESS;
    }
    let for_help = |word: &OsString| {
        ["", "help", "-h", "--help"]
            .iter()
            .any(|help| word == *help)
    };
    if given.arguments.first().is_none_or(for_help) {
        if let Err(failure) = need_nothing("help", given.arguments.len().saturating_sub(1)) {
            return fail(failure);
        }
        say(commands::usage().trim_end());
        return ExitCode::SUCCESS;
    }
    if let Err(why) = commands::dashboard(&given) {
        return fail(Failure::Told(why));
    }
    match Sandbox::of(&given) {
        Ok(None) => {}
        Ok(Some(sandbox)) => {
            let (name, value) = sandbox.enter(&mut given);
            // SAFETY: as below, there is only this thread so far.
            unsafe { std::env::set_var(name, value) }
            scratch::use_dir(sandbox.temporary());
        }
        Err(why) => return fail(Failure::Told(why)),
    }
    let expected = match &given.arguments[..] {
        [flag, home, command, ..]
            if flag == settings::EXPECT_HOME && (command == "accept" || command == "review") =>
        {
            let home = home.to_string_lossy().into_owned();
            given.arguments.drain(..2);
            Some(home)
        }
        _ => None,
    };
    let loaded = match settings::load_for(&given, daemon::kept, expected) {
        Ok(loaded) => loaded,
        Err(Stop::Failure(why)) => return fail(Failure::Told(why)),
        Err(Stop::Exit(code)) => return exit(code),
    };
    // What pefleet.conf exports is for the programs that pefleet calls, and for the search in PATH.
    for (name, value) in &loaded.environment {
        // SAFETY: there is only this thread so far, so nobody reads the environment meanwhile.
        unsafe {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
    }
    let cwd = &loaded.settings.cwd;
    if let Err(error) = std::env::set_current_dir(cwd) {
        let why = format!("cannot go to {}: {error}", cwd.display());
        return fail(Failure::Told(why));
    }
    if let Some(note) = &loaded.note {
        complain(note);
    }
    let words: Vec<String> = given
        .arguments
        .iter()
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    match commands::run(loaded.settings, &words) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => fail(failure),
    }
}

fn fail(failure: Failure) -> ExitCode {
    let (text, code) = match failure {
        Failure::Told(why) => (format!("pefleet: {why}"), 1),
        Failure::Lines(lines) => (lines, 1),
        Failure::Exit(code) => return exit(code),
        Failure::Usage => (commands::usage().trim_end().into(), 2),
    };
    complain(&text);
    exit(code)
}

fn exit(code: i32) -> ExitCode {
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
