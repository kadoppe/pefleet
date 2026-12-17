//! Which lines fit an extended regular expression? Settings have such expressions, and `grep -E` is what they are written
//! for, so this asks `grep` and no library with another language.

use std::ffi::{OsStr, OsString};

use crate::answer::End;
use crate::run;

/// Which lines to give back
#[derive(Clone, Copy)]
pub enum Want {
    /// Those that fit one of the expressions
    Fitting,
    /// The same, but upper and lower case are the same, as far as ASCII has them.
    FittingInAnyCase,
    /// Those that fit none of them
    Others,
}

/// The lines that are wanted, each with its end, or nothing if there are none. Lines are bytes and need not be a text.
///
/// An expression that `grep` does not understand is an error, and never "nothing fits".
pub fn lines(want: Want, expressions: &[&OsStr], input: &[u8]) -> Result<Vec<u8>, End> {
    ask(want, expressions, input, &[("LC_ALL", "C".into())])
}

/// The same for lines that are a text in the language of the person, so that `.` is a character and not a byte
pub fn lines_of_text(want: Want, expression: &OsStr, input: &[u8]) -> Result<Vec<u8>, End> {
    ask(want, &[expression], input, &[])
}

fn ask(
    want: Want,
    expressions: &[&OsStr],
    input: &[u8],
    set: &[(&str, OsString)],
) -> Result<Vec<u8>, End> {
    let mut args = vec![OsStr::new("-a"), OsStr::new("-E")];
    match want {
        Want::Fitting => {}
        Want::FittingInAnyCase => args.push(OsStr::new("-i")),
        Want::Others => args.push(OsStr::new("-v")),
    }
    for expression in expressions {
        args.extend([OsStr::new("-e"), expression]);
    }
    let said = run::output_of(OsStr::new("grep"), &args, set, input);
    let said = said.map_err(|error| End::Broken(format!("cannot ask grep: {error}")))?;
    match said.code {
        // It has found some, or none.
        Some(0 | 1) if said.has_read_all => Ok(said.out),
        Some(0 | 1) => Err(End::Broken("grep has not read all lines".into())),
        _ => Err(End::Broken(format!("grep has failed: {}", said.err.trim()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(want: Want, expression: &str, input: &[u8]) -> Result<Vec<u8>, End> {
        lines(want, &[OsStr::new(expression)], input)
    }

    #[test]
    fn there_are_three_answers() {
        for want in [Want::Fitting, Want::FittingInAnyCase, Want::Others] {
            let none = match want {
                Want::Fitting | Want::FittingInAnyCase => "c",
                Want::Others => "a|b",
            };
            assert_eq!(ask(want, none, b"a\nb\n"), Ok(vec![]));
            assert!(matches!(ask(want, "(", b"a\nb\n"), Err(End::Broken(_))));
        }
        // It stops at once, and what it says counts and not the lines that it has not read.
        let much = b"a\n".repeat(200_000);
        let Err(End::Broken(why)) = ask(Want::Others, "(", &much) else {
            panic!("a wrong expression is no answer");
        };
        assert!(why.starts_with("grep has failed: "), "{why}");
        assert!(why.len() > "grep has failed: ".len());
        let found = ask(Want::FittingInAnyCase, "A$", b"a\nb\n");
        assert_eq!(found, Ok(b"a\n".into()));
        assert_eq!(ask(Want::Fitting, "A$", b"a\nA\n"), Ok(b"A\n".into()));
        assert_eq!(ask(Want::Others, "a", b"a\nA\n"), Ok(b"A\n".into()));
        // Not "Binary file matches"
        assert_eq!(ask(Want::Others, "b", b"a\0\nb\n"), Ok(b"a\0\n".into()));
    }
}
