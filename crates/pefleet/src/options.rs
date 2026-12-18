//! What the commands share: how they read their arguments, and how they end.

use std::collections::VecDeque;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use pefleet_kernel::event::Spot;
use pefleet_kernel::problems::unknown_keys;
use pefleet_kernel::{Event, Kind, Queue, Refusal};
use serde_json::Value;

use crate::chain::{Chain, Halt};
use crate::drivers::delivery::SHORTEN;
use crate::drivers::program::quoted;
use crate::drivers::terminals;
use crate::engine::{Engine, Failure, Fault, complain, now};
use crate::pipelines::{self, Pipeline};
use crate::settings::Settings;
use crate::{files, policy, stop, store};

pub type Done = Result<(), Failure>;

pub fn told<T>(why: impl Into<String>) -> Result<T, Failure> {
    Err(Failure::Told(why.into()))
}

/// Goals that were over leave their files behind, and prompts of other goals may name those. So a new goal must not
/// take them over.
pub fn unused(settings: &Settings, id: &str) -> Done {
    let Some(notes) = files::left_behind(settings, id) else {
        return Ok(());
    };
    let (notes, rm) = (notes.display(), settings.command(&format!("rm {id}")));
    told(format!(
        "{id} was finished before, and its notes are in {notes}. Use another ID, or delete them with: {rm}"
    ))
}

/// The problems of a goal that is new or was changed. If it builds on a goal that has left the queue by itself, say what to do.
pub fn explained(settings: &Settings, failure: Failure, after: &[String]) -> Failure {
    let Failure::Lines(mut lines) = failure else {
        return failure;
    };
    for dependency in after {
        let id = dependency.split('@').next().unwrap_or_default();
        let unknown = lines.contains(&format!("unknown goal in after: {dependency}"));
        if let Some(notes) = files::left_behind(settings, id).filter(|_| unknown) {
            lines += &format!(
                "\n{id} is finished and has left the queue (see {}). Leave it out of --after, and make sure that the goal starts from a branch with its work (--base)",
                notes.join("goal.json").display()
            );
        }
    }
    Failure::Lines(lines)
}

/// Why a new goal fits the policy
pub struct Fit {
    pub reason: String,
    /// Was a policy in force?
    pub policy: bool,
}

/// The reason why a new goal fits the policy, trimmed. Without a policy, a goal needs none, but keeps one that it gets.
/// `command` is what the person would type again, with `--fits` at its end, and `not_done` says that nothing was done.
pub fn need_fit(
    settings: &Settings,
    given: Option<&str>,
    command: &str,
    not_done: &str,
) -> Result<Option<Fit>, Failure> {
    let given = given.map(str::trim);
    if given == Some("") {
        return told("--fits is empty");
    }
    let policy = policy::read(settings)?;
    match (given, policy) {
        (Some(reason), policy) => Ok(Some(Fit {
            reason: reason.to_string(),
            policy: policy.is_some(),
        })),
        (None, None) => Ok(None),
        (None, Some(policy)) => {
            let text = policy.text.trim_end_matches(['\n', '\r']);
            let text = if text.trim().is_empty() {
                "(the file is empty)"
            } else {
                text
            };
            let again = settings.command(&format!("{command} --fits \"REASON\""));
            Err(Failure::Lines(format!(
                "The policy for new goals, from {}:\n\n{text}\n\n{not_done} Say why this goal fits it: {again}",
                policy.path.display()
            )))
        }
    }
}

/// Keep the reason of a goal that is in the queue now. If that fails, the goal still has it, so this only says so.
pub fn keep_fit(settings: &Settings, id: &str, fit: &Fit, command: &str) {
    if let Err(why) = policy::keep(settings, id, &fit.reason, fit.policy, command, now()) {
        complain(&why);
    }
}

pub fn need_queue(engine: &Engine) -> Done {
    if engine.store.path.is_file() {
        return Ok(());
    }
    told(no_queue(&engine.settings))
}

/// In a sandbox, nobody gets a worker in their real terminal only because that is the default.
pub fn need_named_terminal(settings: &Settings) -> Done {
    if settings.sandbox().is_none() || settings.is_terminal_named {
        return Ok(());
    }
    told(format!(
        "in a sandbox, name the terminal for the workers: PEFLEET_BACKEND={}. It is the real one unless you also name a stand-in",
        terminals::names("|")
    ))
}

pub fn no_queue(settings: &Settings) -> String {
    let (path, init) = (settings.queue.display(), settings.command("init"));
    format!("no queue at {path} (create it with: {init})")
}

/// Put the names of the terminals into a text about the options.
pub fn with_terminals(text: &str) -> String {
    text.replace("{{terminals}}", &terminals::names("|"))
}

/// Why the event of the command itself led to nothing
pub fn failure(halt: impl Into<Halt>) -> Failure {
    match halt.into() {
        Halt::Refused(Refusal {
            kind: Kind::Problems,
            text,
        }) => Failure::Lines(text),
        Halt::Refused(Refusal { text: why, .. })
        | Halt::Overtaken(why)
        | Halt::NoQueue(Fault { why, .. })
        | Halt::Crash(why) => Failure::Told(why),
        Halt::Stopped => Failure::Exit(stop::exit_code()),
    }
}

/// The end of what followed from a command. If a person has changed the goal meanwhile, that is no failure.
pub fn finish(engine: &Engine, result: Chain<Queue>) -> Result<Option<Queue>, Failure> {
    match result {
        Ok(queue) => Ok(Some(queue)),
        Err(Halt::Overtaken(line)) => {
            engine.log(&line);
            Ok(None)
        }
        Err(halt) => Err(failure(halt)),
    }
}

/// The options that add up when they are given more than once
const REPEATABLE: &[&str] = &[
    "--after",
    "--not-after",
    "--resources",
    "--artifact",
    "--copy",
    "--asked",
    "--card",
];

/// The options whose value is made of options itself. They are for another program, so they can look like any of ours.
const WITH_OPTIONS: [&str; 1] = ["--agent-args"];

/// The options of a command. Each has a value, except for those that are read with [`Options::flag`].
pub struct Options<'a> {
    words: VecDeque<&'a str>,
    given: Vec<&'a str>,
    /// The usage line of the command, for the answer to an option that it does not know
    usage: &'static str,
}

impl<'a> Options<'a> {
    pub fn of(words: &[&'a str], usage: &'static str) -> Self {
        let words = words.iter().copied().collect();
        let given = Vec::new();
        Self {
            words,
            given,
            usage,
        }
    }

    /// Refuse an option that the command does not have.
    pub fn unknown<T>(&self, option: &str) -> Result<T, Failure> {
        let usage = with_terminals(self.usage);
        told(format!("unknown option: {option}\n{usage}"))
    }

    /// How many words are left
    pub fn left(&self) -> usize {
        self.words.len()
    }

    pub fn pop(&mut self) -> Option<&'a str> {
        self.words.pop_front()
    }

    /// An option without a value. Giving it twice is refused as for any other.
    pub fn flag(&mut self, option: &'a str) -> Result<bool, Failure> {
        if self.given.contains(&option) {
            return told(format!("option given twice: {option}"));
        }
        self.given.push(option);
        Ok(true)
    }

    /// Refuse an option that nothing comes after, or only another option.
    pub fn without_value<T>(&self, option: &str) -> Result<T, Failure> {
        let usage = with_terminals(self.usage);
        told(format!(
            "unknown option, or one without a value: {option}\n{usage}"
        ))
    }

    /// The value after an option. A second one must not silently replace the first, and the next option is none.
    pub fn value_of(&mut self, option: &'a str) -> Result<&'a str, Failure> {
        let Some(value) = self.pop() else {
            return self.without_value(option);
        };
        if is_option(value) && !WITH_OPTIONS.contains(&option) {
            return self.without_value(option);
        }
        if self.given.contains(&option) && !REPEATABLE.contains(&option) {
            return told(format!("option given twice: {option}"));
        }
        self.given.push(option);
        Ok(value)
    }

    /// Where a goal is put: `--first`, or `--ahead-of` with another one
    pub fn spot(&mut self, option: &'a str) -> Result<Spot, Failure> {
        if option == "--first" {
            return self.flag(option).map(|_| Spot::First);
        }
        Ok(Spot::AheadOf(self.value_of(option)?.into()))
    }
}

/// The option that takes the place of a text in the command line
pub const PROMPT_FILE: &str = "--prompt-file";

/// Is all of this an option, such as `-h`, `--force` or `--to=impl`? Not every language has blanks between its words, so
/// a name has only the characters that names of options have.
fn is_option(word: &str) -> bool {
    let name = word.strip_prefix("--").or_else(|| word.strip_prefix('-'));
    let (name, value) = name.map_or(("", ""), |it| it.split_once('=').unwrap_or((it, "")));
    name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !value.contains(char::is_whitespace)
}

/// The text that follows the ID of a goal, and the options. Without a text, the options can have any order.
///
/// A text may begin like an option. It is taken for one if `--prompt-file` is among the words, or if it looks like one
/// as a whole, such as `--force`: that is a mistake, and not something to send to a worker.
pub fn text_and_options<'a, 'b>(words: &'b [&'a str]) -> (Option<&'a str>, &'b [&'a str]) {
    let Some((word, rest)) = words.split_first() else {
        return (None, words);
    };
    if is_option(word) || word.starts_with("--") && words.contains(&PROMPT_FILE) {
        return (None, words);
    }
    (Some(word), rest)
}

/// The words up to the first option, and those from there on
pub fn until_option<'a, 'b>(words: &'b [&'a str]) -> (&'b [&'a str], &'b [&'a str]) {
    let options = words.iter().position(|word| word.starts_with("--"));
    words.split_at(options.unwrap_or(words.len()))
}

/// A longer text is not repeated in an answer. It comes from a file then, as in `$(cat FILE)`, and its line breaks are
/// gone.
const LONGEST_SHOWN: usize = 500;

/// Refuse a text without quotes: it comes as several words, and only the first one would count. The answer has the
/// command as it should be. `before` is what stands before the text, `options` what comes after it, and `what` says
/// what the text is for.
pub fn need_one_text(
    settings: &Settings,
    before: &[&str],
    text: &[&str],
    options: &[&str],
    what: &str,
) -> Done {
    // With a file as well, the mistake is another one.
    if text.iter().skip(1).all(|word| word.is_empty()) || options.contains(&PROMPT_FILE) {
        return Ok(());
    }
    let joined = text.join(" ");
    if joined.len() > LONGEST_SHOWN {
        return told(format!(
            "the {what} has to be one argument, so put it in quotes, as in \"$(cat FILE)\", or use {PROMPT_FILE} FILE"
        ));
    }
    let shown = |word: &&str| quoted(Path::new(word));
    let mut words: Vec<String> = before.iter().map(shown).collect();
    words.push(quoted(Path::new(&joined)));
    words.extend(options.iter().map(shown));
    let command = settings.command(&words.join(" "));
    // Nobody can tell from here whether such a word is an option or belongs to the text.
    let options = match options.is_empty() {
        true => "",
        false => " (if the words from the first -- on belong to it, put them into the quotes too)",
    };
    told(format!(
        "the {what} has to be one argument, so put it in quotes{options}: {command}"
    ))
}

/// The command that gives these words as one text, for an answer. They are left out if they are too long to repeat, or
/// if they look like an option.
pub fn with_text(settings: &Settings, before: &[&str], text: &[&str]) -> String {
    let joined = text.join(" ");
    let shown = |word: &&str| quoted(Path::new(word));
    let mut words: Vec<String> = before.iter().map(shown).collect();
    words.push(
        match joined.len() > LONGEST_SHOWN || joined.starts_with('-') {
            true => "\"...\"".into(),
            false => quoted(Path::new(&joined)),
        },
    );
    settings.command(&words.join(" "))
}

/// The text in the command line, or the one from a file. `what` says what it is for. Call this when all options are
/// read: the standard input can take long to end, and nobody should wait for it to hear of another mistake.
pub fn text_from(
    settings: &Settings,
    written: Option<&str>,
    file: Option<&str>,
    what: &str,
) -> Result<Option<String>, Failure> {
    match (written, file) {
        (Some(_), Some(_)) => told(format!(
            "give the {what} in the command or with {PROMPT_FILE}, not both"
        )),
        (Some("-"), None) => told(format!(
            "to read the {what} from standard input, use {PROMPT_FILE} -"
        )),
        (Some(text), None) if text.len() > LONGEST => told(too_long(text, what, "")),
        (written, None) => Ok(written.map(String::from)),
        (None, Some(file)) => read_text(settings, file, what).map(Some),
    }
}

/// The most bytes of a text. A terminal can get the request as an argument, and Linux allows less than 128 KiB for one.
/// A longer text would park the goal later, when it is sent. The request also has the texts of the step and the rules,
/// so a shorter one can still be too long then.
pub const LONGEST: usize = 100_000;

/// `place` says where the text is, if it is not in the command.
fn too_long(text: &str, what: &str, place: &str) -> String {
    let length = text.len();
    format!("the {what} is too long{place} ({length} bytes, at most {LONGEST}). {SHORTEN}")
}

/// The text in a file, or with `-` the standard input. `what` says what it is for. As with `$(cat FILE)`, the ends of
/// lines at its end do not count.
pub fn read_text(settings: &Settings, file: &str, what: &str) -> Result<String, Failure> {
    let shown = match file {
        "" => return told(format!("{PROMPT_FILE} needs the name of a file")),
        "-" => "standard input",
        file => file,
    };
    let mut bytes = Vec::new();
    let read = match file {
        "-" => io::stdin().read_to_end(&mut bytes).map(drop),
        file => fs::read(settings.here.join(file)).map(|read| bytes = read),
    };
    read.map_err(|error| format!("cannot read the {what}: {shown}: {error}"))?;
    let text = str::from_utf8(store::without_mark(&bytes)).ok();
    // UTF-16 can look like UTF-8 with these in between, and no program takes them in an argument.
    let Some(text) = text.filter(|text| !text.contains('\0')) else {
        return told(format!("the {what} is not text in UTF-8: {shown}"));
    };
    if text.trim().is_empty() {
        return told(format!("the {what} is empty: {shown}"));
    }
    let text = text.trim_end_matches(['\n', '\r']);
    if text.len() > LONGEST {
        return told(too_long(text, what, &format!(": {shown}")));
    }
    Ok(text.into())
}

pub const CANNOT_PARSE: &str = "cannot parse the arguments";

/// The steps in a file. `shown` is what the user calls it. A key that pefleet does not know is refused here, because
/// otherwise a check with a misspelled key would never run, and nobody would hear of it.
pub fn read_steps(
    settings: &Settings,
    file: &Path,
    what: &str,
    shown: &str,
) -> Result<Value, Failure> {
    let steps = read_document(file, what, shown)?;
    if pefleet_kernel::pipelines::has_base(&steps) {
        return told(format!(
            "{shown}: the {what} have to be a list of steps. Only a pipeline of your own can name a base"
        ));
    }
    refuse_unknown(settings, file, shown, &steps)?;
    Ok(steps)
}

fn read_document(file: &Path, what: &str, shown: &str) -> Result<Value, Failure> {
    let Some(mut documents) = files::documents(file) else {
        return told(format!("cannot read the {what}: {shown}"));
    };
    match (documents.pop(), documents.is_empty()) {
        (Some(steps), true) => Ok(steps),
        _ => told(CANNOT_PARSE),
    }
}

fn refuse_unknown(settings: &Settings, file: &Path, shown: &str, steps: &Value) -> Done {
    let unknown = unknown_keys(steps);
    if unknown.is_empty() {
        return Ok(());
    }
    let mut lines: String = unknown
        .iter()
        .map(|line| format!("{shown}: {line}\n"))
        .collect();
    lines += &format!(
        "Such a key is misspelled, or needs a newer pefleet. If it is your own, such as a comment, take it out. Change it {}",
        files::correct_pipeline(settings, file)
    );
    Err(Failure::Lines(lines))
}

/// The file of the pipeline that goes by this name here
pub fn pipeline_file(settings: &Settings, name: &str) -> Option<PathBuf> {
    files::find(settings, "pipelines", &format!("{name}.json"))
}

/// The pipeline that goes by this name here, with its file, put together with its base if it has one
pub fn open_pipeline(settings: &Settings, name: &str) -> Result<(PathBuf, Pipeline), Failure> {
    if !files::is_pipeline_name(name) {
        return told(format!("malformed pipeline name: {name}"));
    }
    let Some(file) = pipeline_file(settings, name) else {
        let there = files::pipelines(settings).join(", ");
        return told(format!("no such pipeline: {name} (there are: {there})"));
    };
    let shown = file.to_string_lossy().into_owned();
    let content = read_document(&file, "pipeline", &shown)?;
    let pipeline = pipelines::put_together(settings, &file, content).map_err(|lines| {
        let repair = pipelines::repair(&file);
        Failure::Lines(format!("{}\nRepair: {repair}", lines.join("\n")))
    })?;
    if pipeline.base.is_none() {
        refuse_unknown(settings, &file, &shown, &pipeline.steps)?;
    }
    Ok((file, pipeline))
}

pub fn read_pipeline(settings: &Settings, name: &str) -> Result<Value, Failure> {
    open_pipeline(settings, name).map(|(_, pipeline)| pipeline.steps)
}

pub fn separated(names: &str) -> Vec<&str> {
    names.split(',').filter(|name| !name.is_empty()).collect()
}

/// Change the queue, and do what follows from it.
pub fn change(engine: &Engine, event: &Event) -> Done {
    let settled = engine.settle(event, &mut |_| Ok(())).map_err(failure)?;
    finish(engine, engine.follow(settled)).map(drop)
}
