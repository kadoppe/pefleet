//! A hint for `PEFLEET_WORKTREE_SETUP=npm ci` in `pefleet.conf`, the mistake of beginners. For bash, this is the command
//! `ci` with a variable that is gone afterwards. The file is only read for this and never run, one line at a time and
//! without the grammar of bash. So this can miss a line, or name one that is meant, and it stays a hint.

use std::fs;

use crate::files::Flaw;
use crate::settings::Settings;

/// The lines that set nothing, each with what to write instead
pub fn slips(settings: &Settings) -> Vec<Flaw> {
    // The file may have set another home for everything else.
    let home = settings
        .place
        .as_ref()
        .map_or(&settings.home, |it| &it.home);
    let file = home.join("pefleet.conf");
    if !file.is_file() {
        return Vec::new();
    }
    let text = fs::read(file).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let found = (1..).zip(text.lines()).filter_map(|(number, line)| {
        let (name, value, words) = parts(line)?;
        if !Settings::is_known(name) || settings.is_set_by_conf(name) {
            return None;
        }
        let (command, whole) = (words[0], format!("{value} {}", words.join(" ")));
        Some(Flaw {
            why: format!(
                "line {number} of pefleet.conf does not set {name}, so it has no effect: {name}={whole}. For bash, the value ends at the first space, and what follows is a command, which runs each time you call pefleet"
            ),
            repair: Some(format!(
                "put the whole value into quotes: {name}='{}'. If you do want to run {command}, write env before {name}",
                whole.trim_start()
            )),
        })
    });
    found.collect()
}

/// The name, the value and the words after it, if the line is made of plain words and the second one is a command
fn parts(line: &str) -> Option<(&str, &str, Vec<&str>)> {
    let (name, rest) = line.split_once('=')?;
    let mut words = rest
        .split_whitespace()
        .take_while(|it| !it.starts_with('#'));
    let value = match rest.starts_with([' ', '\t']) {
        true => "",
        false => words.next()?,
    };
    let words: Vec<&str> = words.collect();
    let plain = |c: char| c.is_alphanumeric() || "/._-+@%:,=".contains(c);
    let is_plain = |word: &&str| word.chars().all(plain);
    // `A=1 B=2` sets both.
    let is_name = |text: &str| text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let sets = |word: &&str| word.split_once('=').is_some_and(|(name, _)| is_name(name));
    let is_command = words.first().is_some_and(|word| !sets(word));
    (is_command && is_plain(&value) && words.iter().all(is_plain)).then_some((name, value, words))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_words_with_a_command_count() {
        for (line, value, words) in [
            ("X=npm ci", "npm", &["ci"][..]),
            ("X= npm ci", "", &["npm", "ci"]),
            ("X=--model\tbig --a=b  # why", "--model", &["big", "--a=b"]),
        ] {
            assert_eq!(parts(line), Some(("X", value, words.to_vec())), "{line}");
        }
        for line in [
            "",
            "X",
            "X=",
            "X=1",
            "X=1 ",
            "X=1 # npm ci",
            "# X=npm ci # why",
            "X=1 Y=2",
            "X='npm ci'",
            "X=\"npm ci\"",
            "X=npm\\ ci",
            "X=(a b)",
            "X=$(a b)",
            "X=$A b",
            "X=a b; c",
            "X=a b && c",
            "X=a b | c",
            "X=a b >c",
            "X=a 'b'",
            "X=a *.b",
            ": \"${X:=a b}\"",
        ] {
            assert!(!parts(line).is_some_and(|it| it.0 == "X"), "{line}");
        }
    }
}
