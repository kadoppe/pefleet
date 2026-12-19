//! The command `orchestrate`: the session in which a person talks to an agent about the queue.

use crate::drivers::Conversation;
use crate::engine::{Engine, Failure, complain};
use crate::options::{Done, need_queue, told};
use crate::settings::Settings;

/// `words` are arguments for the agent. This returns only if no agent was started, because pefleet becomes it.
pub fn run(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let settings = &engine.settings;
    let name = settings.session_name();
    let agent = settings.for_person().map_err(Failure::Told)?;
    let session = agent
        .prepare(&settings.cwd, &name, &briefing(settings), words)
        .map_err(Failure::Told)?;
    let (program, args) = match session {
        Conversation::AlreadyRunning(session) => {
            let (dir, conf) = (session.dir.display(), settings.home.join("pefleet.conf"));
            return told(format!(
                "the session \"{name}\" is running already, in {dir} ({})\nIf that one is for another queue, set PEFLEET_ORCHESTRATE_NAME in {}",
                session.how,
                conf.display()
            ));
        }
        Conversation::Start {
            program,
            args,
            warning,
        } => {
            if let Some(why) = warning {
                complain(&format!("pefleet: {why}"));
            }
            (program, args)
        }
    };
    name_tab(settings, &name);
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
