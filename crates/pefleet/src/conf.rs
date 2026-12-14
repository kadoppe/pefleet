//! Lines of `pefleet.conf` that run a command where a person wanted to set a value: `PEFLEET_WORKTREE_SETUP=npm ci`. For
//! bash, that is the command `ci`, with a variable that is gone afterwards.
//!
//! The file is only read for this and never run. [`Script::read`] finds such commands. A script can mean one, as in
//! `PEFLEET_TOKEN=x ./helper`, so [`slips`] names only those that can hardly be meant. When in doubt, it says nothing.

use std::collections::BTreeSet;
use std::fs;

use crate::drivers::program::Program;
use crate::files::Flaw;
use crate::settings::{Holds, Settings};

/// With one of these in the file, a word can stand for something that is not known here, or bash may never get to it.
const UNSURE: [&str; 7] = [".", "source", "eval", "cd", "pushd", "return", "exit"];

/// What bash runs without a file. Those that are also words of its grammar are none after an assignment.
const BUILTINS: &str = ". : [ alias bg bind break builtin caller cd command compgen complete compopt continue declare dirs disown echo enable eval exec exit export false fc fg getopts hash help history jobs kill let local logout mapfile popd printf pushd pwd read readarray readonly return set shift shopt source suspend test times trap true type typeset ulimit umask unalias unset wait";

/// Common values that are programs too. Nobody wants to run one of these as the beginning of a command line.
const VALUES: [&str; 4] = ["true", "false", "yes", "test"];

/// What is wrong with the file, each with the line to write instead
pub fn slips(settings: &Settings) -> Vec<Flaw> {
    // The file may have set another home for everything else.
    let home = settings
        .place
        .as_ref()
        .map_or(&settings.home, |it| &it.home);
    let file = home.join("pefleet.conf");
    // Reading a pipe would wait for somebody who writes.
    let text = Some(&file).filter(|it| it.is_file()).map(fs::read);
    let Some(Ok(text)) = text else {
        return Vec::new();
    };
    let script = Script::read(&text);
    let found = script.prefixed.iter();
    let found = found.filter(|it| !settings.is_set_by_conf(&it.name));
    found.filter_map(|it| script.judge(it, settings)).collect()
}

/// A command with a setting before it
#[derive(Debug, PartialEq, Eq)]
struct Prefixed {
    line: usize,
    name: String,
    value: String,
    command: String,
    /// The value and everything after it in this line, without a comment
    rest: String,
}

/// What is known about the file without running it
#[derive(Debug, Default)]
struct Script {
    /// Those that run whenever the file does: outside of functions, conditions and loops
    prefixed: Vec<Prefixed>,
    commands: BTreeSet<String>,
    functions: BTreeSet<String>,
}

impl Script {
    fn judge(&self, it: &Prefixed, settings: &Settings) -> Option<Flaw> {
        let Prefixed {
            line,
            name,
            value,
            command,
            rest,
        } = it;
        if self.functions.contains(command) {
            return None;
        }
        let exists = |word: &str| Program::new(word).find().is_some();
        let is_sure = !UNSURE.iter().any(|it| self.commands.contains(*it));
        let is_builtin = BUILTINS.split(' ').any(|it| it == command);
        let is_lost = is_sure && is_plain(command) && !is_builtin && !exists(command);
        // A value that begins like a command line, where nobody would give a single word to another program
        let holds = settings.holds(name);
        let is_cut = match holds {
            Holds::CommandLine => value.is_empty() || is_plain(value),
            Holds::Unknown => {
                let begins = value.starts_with('-') || exists(value);
                let is_word = is_plain(value) && !VALUES.contains(&value.as_str());
                is_word && begins && is_plain(command) && !command.contains('/')
            }
            _ => false,
        };
        if !is_lost && !is_cut {
            return None;
        }
        let why = format!(
            "line {line} of pefleet.conf does not set {name}, so it has no effect: {name}={value} {command}. For bash, the value ends at the first space, and what follows is a command, which runs each time you call pefleet"
        );
        // Not if something else may follow the value, or if it would mean another thing between quotes
        let is_clear = !rest.contains(['\'', '"', '\n', ';', '$', '`', '~', '*'])
            && !rest.contains("PEFLEET_");
        let mut repair = match holds {
            Holds::Word => {
                "write nothing but the value, and quotes around it if it has a space".into()
            }
            Holds::Paths if is_clear => {
                let paths: Vec<&str> = rest.split_whitespace().collect();
                format!("put colons between the paths: {name}='{}'", paths.join(":"))
            }
            Holds::Paths => "put colons between the paths, and the whole value into quotes".into(),
            _ if is_clear => format!("put the whole value into quotes: {name}='{rest}'"),
            _ => "put the whole value into quotes".into(),
        };
        if !is_lost {
            repair += &format!(". If you want to run {command}, write env before {name}");
        }
        if holds == Holds::Unknown {
            repair += ". pefleet itself has no setting of this name. If no extension of yours reads it, look the name up in docs/REFERENCE.md";
        }
        Some(Flaw {
            why,
            repair: Some(repair),
        })
    }

    fn read(text: &[u8]) -> Script {
        let mut script = Script::default();
        let mut reader = Reader { text, at: 0 };
        // How many conditions, loops and groups in braces this is in
        let mut depth = 0_usize;
        // Does it depend on another command whether this one runs? And has nothing come after that one yet?
        let (mut depends, mut joined) = (false, false);
        // Can the next word be a command?
        let mut begins = true;
        let mut setting: Option<(usize, String, usize)> = None;
        // A command whose line has not ended yet, and where its value begins
        let mut open: Option<(Prefixed, usize)> = None;
        let mut last = String::new();
        let mut documents: Vec<(Vec<u8>, bool)> = Vec::new();
        loop {
            let next = reader.peek(0);
            if matches!(next, None | Some(b'\n' | b'#'))
                && let Some((mut found, start)) = open.take()
            {
                found.rest = lossy(text[start..reader.at].trim_ascii());
                script.prefixed.push(found);
            }
            let Some(byte) = next else { return script };
            match byte {
                b' ' | b'\t' => reader.at += 1,
                b'\\' if reader.peek(1) == Some(b'\n') => reader.at += 2,
                b'#' => reader.skip_line(),
                b'\n' => {
                    reader.at += 1;
                    for (end, tabs) in documents.drain(..) {
                        reader.skip_document(&end, tabs);
                    }
                    (begins, setting) = (true, None);
                    depends &= joined;
                }
                b'&' if reader.peek(1) == Some(b'>') => reader.at += 1,
                b';' | b'&' | b'|' | b')' => {
                    joined = byte == b'|' || byte == b'&' && reader.peek(1) == Some(b'&');
                    depends = joined;
                    reader.at += if reader.peek(1) == Some(byte) { 2 } else { 1 };
                    (begins, setting) = (true, None);
                }
                b'<' | b'>' => {
                    // With a redirection, it looks like a command that is meant.
                    setting = None;
                    if reader.peek(1) == Some(b'(') {
                        reader.at += 1;
                        reader.skip_parentheses();
                        begins = false;
                        continue;
                    }
                    let start = reader.at;
                    while matches!(reader.peek(0), Some(b'<' | b'>' | b'&' | b'|')) {
                        reader.at += 1;
                    }
                    let is_document = &text[start..reader.at] == b"<<";
                    let tabs = is_document && reader.peek(0) == Some(b'-');
                    reader.at += usize::from(tabs);
                    reader.skip_blanks();
                    let word = reader.word();
                    if is_document {
                        let quotes = |byte: &u8| !b"'\"\\".contains(byte);
                        documents.push((word.iter().copied().filter(quotes).collect(), tabs));
                    }
                }
                b'(' => {
                    reader.skip_parentheses();
                    if !begins {
                        script.functions.insert(last.clone());
                    }
                    begins = !begins;
                    setting = None;
                }
                _ => {
                    let start = reader.at;
                    let word = lossy(reader.word());
                    joined = false;
                    // `2>` is a redirection with a number.
                    let is_number = word.bytes().all(|byte| byte.is_ascii_digit());
                    if !begins || is_number && matches!(reader.peek(0), Some(b'<' | b'>')) {
                        continue;
                    }
                    if let Some(name) = assigned(&word) {
                        let value = start + name.len() + 1;
                        if name.starts_with("PEFLEET_") && text.get(value - 1) == Some(&b'=') {
                            let line = 1 + text[..start].iter().filter(|it| **it == b'\n').count();
                            setting = Some((line, name.into(), value));
                        }
                        continue;
                    }
                    if let Some((line, name, value)) = setting.take() {
                        if depth == 0 && !depends && open.is_none() {
                            let mut found = Reader { text, at: value };
                            let found = Prefixed {
                                line,
                                name,
                                value: lossy(found.word()),
                                command: word.clone(),
                                rest: String::new(),
                            };
                            open = Some((found, value));
                        }
                    } else {
                        match &*word {
                            "then" | "elif" | "else" | "do" | "!" | "time" => continue,
                            "{" | "if" | "while" | "until" => {
                                depth += 1;
                                continue;
                            }
                            "for" | "case" | "select" => depth += 1,
                            "}" | "fi" | "done" | "esac" => depth = depth.saturating_sub(1),
                            "function" => {
                                reader.skip_blanks();
                                script.functions.insert(lossy(reader.word()));
                                reader.skip_blanks();
                                if reader.peek(0) == Some(b'(') {
                                    reader.skip_parentheses();
                                }
                                continue;
                            }
                            _ => {}
                        }
                    }
                    script.commands.insert(word.clone());
                    last = word;
                    begins = false;
                }
            }
        }
    }
}

/// The name, if this word is an assignment: `NAME=`, `NAME+=` or `NAME[1]=`
fn assigned(word: &str) -> Option<&str> {
    let end = word.find(|c: char| !c.is_ascii_alphanumeric() && c != '_')?;
    let (name, rest) = word.split_at(end);
    let assigns = rest.starts_with('=')
        || rest.starts_with("+=")
        || rest.starts_with('[') && (rest.contains("]=") || rest.contains("]+="));
    (assigns && !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit())).then_some(name)
}

/// Does the word stand for itself, without quotes, variables or patterns?
fn is_plain(word: &str) -> bool {
    let plain = |c: char| c.is_alphanumeric() || "/._-+@%:,=".contains(c);
    !word.is_empty() && word.chars().all(plain)
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Goes through a script as bash does, as far as that is needed to find where words and commands begin. What has no end
/// goes to the end of the file.
struct Reader<'a> {
    text: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn peek(&self, ahead: usize) -> Option<u8> {
        self.text.get(self.at + ahead).copied()
    }

    fn skip(&mut self, count: usize) {
        self.at = (self.at + count).min(self.text.len());
    }

    fn skip_blanks(&mut self) {
        while matches!(self.peek(0), Some(b' ' | b'\t')) {
            self.at += 1;
        }
    }

    /// Up to the end of the line, which stays
    fn skip_line(&mut self) {
        while self.peek(0).is_some_and(|byte| byte != b'\n') {
            self.at += 1;
        }
    }

    /// The text after `<<`, with the line that ends it
    fn skip_document(&mut self, end: &[u8], tabs: bool) {
        while self.at < self.text.len() {
            let start = self.at;
            self.skip_line();
            let mut line = &self.text[start..self.at];
            self.skip(1);
            while let Some(rest) = line.strip_prefix(b"\t").filter(|_| tabs) {
                line = rest;
            }
            if line == end {
                return;
            }
        }
    }

    fn word(&mut self) -> &'a [u8] {
        let start = self.at;
        while let Some(byte) = self.peek(0) {
            let is_list = byte == b'(' && self.at > start && self.text[self.at - 1] == b'=';
            if is_list {
                self.skip_parentheses();
            } else if b" \t\n;&|<>()".contains(&byte) {
                break;
            } else {
                self.skip_part();
            }
        }
        &self.text[start..self.at]
    }

    /// One character, or everything that belongs together because of it
    fn skip_part(&mut self) {
        match (self.peek(0), self.peek(1)) {
            (Some(b'\\'), _) => self.skip(2),
            (Some(b'\''), _) => self.skip_quoted(b'\'', false),
            (Some(b'"'), _) => self.skip_text(),
            (Some(b'`'), _) => self.skip_quoted(b'`', true),
            (Some(b'$'), Some(b'\'')) => {
                self.at += 1;
                self.skip_quoted(b'\'', true);
            }
            (Some(b'$'), Some(b'(')) => {
                self.at += 1;
                self.skip_parentheses();
            }
            (Some(b'$'), Some(b'{')) => {
                self.skip(2);
                while self.peek(0).is_some_and(|byte| byte != b'}') {
                    self.skip_part();
                }
                self.skip(1);
            }
            _ => self.skip(1),
        }
    }

    /// From one quote to the next
    fn skip_quoted(&mut self, quote: u8, escapes: bool) {
        self.skip(1);
        while let Some(byte) = self.peek(0) {
            self.skip(if escapes && byte == b'\\' { 2 } else { 1 });
            if byte == quote {
                return;
            }
        }
    }

    /// The same for `"`, where single quotes mean nothing, but `$(` does
    fn skip_text(&mut self) {
        self.skip(1);
        while let Some(byte) = self.peek(0) {
            match byte {
                b'"' => return self.skip(1),
                b'\'' => self.skip(1),
                _ => self.skip_part(),
            }
        }
    }

    fn skip_parentheses(&mut self) {
        self.skip(1);
        while let Some(byte) = self.peek(0) {
            match byte {
                b')' => return self.skip(1),
                b'(' => self.skip_parentheses(),
                b'#' if self.text[self.at - 1].is_ascii_whitespace() => self.skip_line(),
                _ => self.skip_part(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The line, the name, the value, the command, and the rest of the line
    fn found(text: &str) -> Vec<(usize, String, String, String, String)> {
        let found = Script::read(text.as_bytes()).prefixed.into_iter();
        found
            .map(|it| (it.line, it.name, it.value, it.command, it.rest))
            .collect()
    }

    #[test]
    fn a_setting_before_a_command_is_found() {
        for (text, line, value, command, rest) in [
            ("PEFLEET_X=npm install", 1, "npm", "install", "npm install"),
            ("\n  PEFLEET_X=npm  ci # why\n", 2, "npm", "ci", "npm  ci"),
            ("A=1 PEFLEET_X=a b\n", 1, "a", "b", "a b"),
            ("PEFLEET_X=a b && c d; e\nf", 1, "a", "b", "a b && c d; e"),
            ("if x; then y; fi; PEFLEET_X=a b", 1, "a", "b", "a b"),
            ("[ x ] && A=1\nPEFLEET_X=a b", 2, "a", "b", "a b"),
            ("PEFLEET_X= a b", 1, "", "a", "a b"),
            ("PEFLEET_X=a \\\n  b\n", 1, "a", "b", "a \\\n  b"),
            ("PEFLEET_X='a b' c", 1, "'a b'", "c", "'a b' c"),
            ("f() { x; }\nPEFLEET_X=a b", 2, "a", "b", "a b"),
            ("cat <<E\nit's\nE\nPEFLEET_X=a b", 4, "a", "b", "a b"),
            ("cat <<-'E'\n\tE\nPEFLEET_X=a b", 3, "a", "b", "a b"),
            ("A=\"$(echo \"it's\")\"\nPEFLEET_X=a b", 2, "a", "b", "a b"),
            ("case $A in a) x;; esac\nPEFLEET_X=a b", 2, "a", "b", "a b"),
        ] {
            let expected =
                [line.to_string().as_str(), "PEFLEET_X", value, command, rest].map(String::from);
            let all = found(text);
            let [(line, name, value, command, rest)] = &all[..] else {
                panic!("{text}: {all:?}")
            };
            let actual = [&line.to_string(), name, value, command, rest].map(String::clone);
            assert_eq!(actual, expected, "{text}");
        }
    }

    #[test]
    fn what_only_looks_like_it_is_not_found() {
        for text in [
            "PEFLEET_X=1",
            "PEFLEET_X=1 PEFLEET_Y=2 # npm install",
            "# PEFLEET_X=npm install",
            "PEFLEET_X='npm install' PEFLEET_Y=\"a b\"",
            "PEFLEET_X=npm\\ install",
            "PEFLEET_X=(a b)\nPEFLEET_X+=(c d)",
            "PEFLEET_X=$(echo a b)\nPEFLEET_X=`echo a b`\nPEFLEET_X=${A:-b c}",
            "PEFLEET_X=$'it\\'s a'",
            "PEFLEET_X=\"two\nPEFLEET_X=npm install\"",
            "cat <<E\nPEFLEET_X=npm install\nE\n",
            "cat <<-\"E\" >x\nPEFLEET_X=npm install\n\tE\n",
            "export PEFLEET_X=npm install",
            ": \"${PEFLEET_X:=npm install}\"",
            "[ \"$PEFLEET_X\" = a ] && PEFLEET_X=b || PEFLEET_X=c",
            "A=$(PEFLEET_X=npm install)\n(PEFLEET_X=npm install)",
            "f() {\n  PEFLEET_X=npm install\n}\nfunction g { PEFLEET_X=a b; }",
            "PEFLEET_X=1 >x helper\nPEFLEET_X=1 &>x helper\nPEFLEET_X=1 2>x helper",
            "OTHER=npm install",
            // Whether it runs is up to something else.
            "if x; then PEFLEET_X=npm install; fi",
            "for a in b; do\nPEFLEET_X=npm install\ndone",
            "case $A in a) PEFLEET_X=npm install;; esac",
            "x && PEFLEET_X=npm install\nx ||\n PEFLEET_X=npm install",
            "PEFLEET_X=1; npm install\nPEFLEET_X=1 && npm install",
            // Broken, so that nothing is known after it
            "A='\nPEFLEET_X=npm install",
            "A=$(\\",
        ] {
            assert_eq!(found(text), [], "{text}");
        }
    }
}
