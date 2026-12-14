//! The command `orchestrate`: the session in which a person talks to an agent about the queue. It has a name by
//! which it can be found, and there is one for each queue.

use crate::commands::{Done, need_queue, told};
use crate::drivers::{Conversation, Harness};
use crate::engine::{Engine, complain};
use crate::settings::Settings;

/// `words` are arguments for the agent. This returns only if no agent was started, because pefleet becomes it.
pub fn run(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let settings = &engine.settings;
    let (harness, name) = (settings.harness(), settings.session_name());
    let resume = match harness.running() {
        Ok(running) => {
            if let Some(session) = running.iter().find(|session| session.name == name) {
                let (dir, conf) = (session.dir.display(), settings.home.join("pefleet.conf"));
                return told(format!(
                    "the session \"{name}\" is running already, in {dir} ({})\nIf that one is for another queue, set PEFLEET_ORCHESTRATE_NAME in {}",
                    session.how,
                    conf.display()
                ));
            }
            harness.ended(&settings.cwd, &name, &running)
        }
        // An old one may be running too. Two processes in one session would damage it.
        Err(why) => {
            complain(&format!(
                "pefleet: {why}, so it does not resume an earlier one"
            ));
            None
        }
    };
    name_tab(settings, &name);
    let (program, args) = harness.conversation(&Conversation {
        name: &name,
        briefing: &briefing(settings),
        resume: resume.as_deref(),
        words,
    });
    told(program.replace(&args))
}

/// How to look after a queue is not part of it.
fn briefing(settings: &Settings) -> String {
    format!(
        "In this session, a person looks after a queue of pefleet, which runs coding agents in parallel from a queue of goals. The state of this queue is in {}. `{}` lists the commands. If the person asks what slows them down, run `{}`.",
        settings.home.display(),
        settings.command("help"),
        settings.command("insights --json")
    )
}

/// The setting for the terminal is about workers, and the person may be in another one. Or in one inside of
/// another: then both tabs show this session.
fn name_tab(settings: &Settings, name: &str) {
    let variable = |name: &str| std::env::var(name).ok();
    for terminal in settings.all_terminals() {
        if let Some(Err(why)) = terminal.name_tab(&variable, name) {
            complain(&format!("pefleet: cannot name the tab: {why}"));
        }
    }
}
