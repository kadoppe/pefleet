use std::io::Read;
use std::process::ExitCode;

use pefleet::commands;
use pefleet::drivers::reports;
use pefleet::engine::{Failure, complain, say};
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
    let given = match Given::of_this_process() {
        Ok(given) => given,
        Err(why) => return fail(Failure::Told(why)),
    };
    // Before the settings, so that it also works with a broken pefleet.conf
    if given
        .arguments
        .first()
        .is_some_and(|word| word == "--version")
    {
        say(concat!("pefleet ", env!("CARGO_PKG_VERSION")));
        return ExitCode::SUCCESS;
    }
    let loaded = match settings::load(&given) {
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
        Failure::Usage => (commands::USAGE.trim_end().into(), 2),
    };
    complain(&text);
    exit(code)
}

fn exit(code: i32) -> ExitCode {
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
