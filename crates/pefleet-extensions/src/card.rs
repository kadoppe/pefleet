//! `$PEFLEET_PROGRAM card`: questions to a person, which pefleet keeps until they have answered. An extension writes one,
//! looks how it stands, takes the answer and closes it. pefleet says what may be in a card, and checks that.

use std::ffi::OsStr;

use crate::run;

/// What pefleet has said to one call: its output, or why it has failed, which is the last line of its error before a hint
pub type Said = Result<Vec<u8>, String>;

/// Ask the program that runs the extension about cards, with these arguments and something to read.
pub fn card(program: &OsStr, args: &[&OsStr], input: &[u8]) -> Said {
    let args: Vec<&OsStr> = [OsStr::new("card")]
        .into_iter()
        .chain(args.iter().copied())
        .collect();
    let said = run::output_of(program, &args, &[], input)
        .map_err(|error| format!("pefleet cannot be started: {error}"))?;
    match said.succeeded() {
        true => Ok(said.out),
        false => Err(reason(&said.err)),
    }
}

/// The last line of an error is the reason. What follows a line with "hint: " is not part of it.
fn reason(err: &str) -> String {
    let lines = err.lines().take_while(|line| !line.starts_with("hint: "));
    let last = lines.filter(|line| !line.is_empty()).last();
    last.unwrap_or("no answer").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reason_is_the_last_line_before_a_hint() {
        assert_eq!(reason("one\ntwo\n\nhint: three\n"), "two");
        assert_eq!(reason(""), "no answer");
    }

    #[test]
    fn a_program_that_cannot_be_started_says_so() {
        let said = card(OsStr::new("/no/such/program"), &[], b"");
        assert!(said.unwrap_err().starts_with("pefleet cannot be started: "));
    }
}
