//! What the commands share: how they read their arguments, and how they end.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use pefleet_kernel::event::Spot;
use pefleet_kernel::{Kind, Queue, Refusal};
use serde_json::Value;

use crate::chain::{Chain, Halt};
use crate::drivers::terminals;
use crate::engine::{Engine, Failure};
use crate::settings::Settings;
use crate::{files, stop};

pub type Done = Result<(), Failure>;

pub fn told<T>(why: impl Into<String>) -> Result<T, Failure> {
    Err(Failure::Told(why.into()))
}

pub fn need_queue(engine: &Engine) -> Done {
    if engine.store.path.is_file() {
        return Ok(());
    }
    told(no_queue(&engine.settings))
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
        | Halt::NoQueue(why)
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
const REPEATABLE: [&str; 6] = [
    "--after",
    "--not-after",
    "--resources",
    "--artifact",
    "--copy",
    "--asked",
];

/// The options of a command. Each has a value, except for those that are read with [`Options::flag`].
pub struct Options<'a> {
    words: VecDeque<&'a str>,
    given: Vec<&'a str>,
}

impl<'a> Options<'a> {
    pub fn of(words: &[&'a str]) -> Self {
        let words = words.iter().copied().collect();
        let given = Vec::new();
        Self { words, given }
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

    /// The value after an option. A second one must not silently replace the first.
    pub fn value_of(&mut self, option: &'a str) -> Result<&'a str, Failure> {
        let Some(value) = self.pop() else {
            return told(format!("unknown option, or one without a value: {option}"));
        };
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

pub const CANNOT_PARSE: &str = "cannot parse the arguments";

/// The steps in a file. `shown` is what the user calls it.
pub fn read_steps(file: &Path, what: &str, shown: &str) -> Result<Value, Failure> {
    let Some(mut documents) = files::documents(file) else {
        return told(format!("cannot read the {what}: {shown}"));
    };
    match (documents.pop(), documents.is_empty()) {
        (Some(steps), true) => Ok(steps),
        _ => told(CANNOT_PARSE),
    }
}

/// The file of the pipeline that goes by this name here
pub fn pipeline_file(settings: &Settings, name: &str) -> Option<PathBuf> {
    files::find(settings, "pipelines", &format!("{name}.json"))
}

pub fn read_pipeline(settings: &Settings, name: &str) -> Result<Value, Failure> {
    if !files::is_pipeline_name(name) {
        return told(format!("malformed pipeline name: {name}"));
    }
    match pipeline_file(settings, name) {
        Some(file) => read_steps(&file, "pipeline", &file.to_string_lossy()),
        None => {
            let there = files::pipelines(settings).join(", ");
            told(format!("no such pipeline: {name} (there are: {there})"))
        }
    }
}

pub fn separated(names: &str) -> Vec<&str> {
    names.split(',').filter(|name| !name.is_empty()).collect()
}
