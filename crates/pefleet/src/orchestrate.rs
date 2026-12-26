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
        "In this session, a person looks after a queue of pefleet, which runs coding agents in parallel from a queue of goals. The state of this queue is in {}. `{}` lists the commands. Use this same program and queue for listening, pending batches, acknowledgements and inbox --here. If the person asks what slows them down, run `{}`. \
         You may inspect the repository, manage the queue, prepare issues and cards and review worker results within your authority. \
         Leave implementation and tests to queue workers. \
         Never draft patches, change scripts or workflows, write automatic approval conditions or run implementation tests here, even in private scratch space or while waiting. \
         For a one-off exception, flag overlapping work and ask the person to name the task in a separate coding session. Do not start an agent outside the queue. \
         For queued work, check `{}` and related issues, branches and pull requests first. \
         Report matching goals and send fixes back to their workers with permission. \
         For new work, check policy and approvals, prepare a prose brief and use `{}` with --fits and --from where applicable. \
         Stop at a draft if asked. \
         If required issue approval is missing or uncertain, even without a tracker, report what is waiting and stop. \
         Never approve it yourself or bypass a refusal. \
         Verify with `{}` and `{}` before reporting or retrying. \
         Distinguish a draft from a queued goal. \
         For an existing goal, give its ID and observed state or say if unknown. \
         Only report a running worker when confirmed.",
        settings.home.display(),
        settings.queue_command("help"),
        settings.queue_command("insights --json"),
        settings.queue_command("list"),
        settings.queue_command("add"),
        settings.queue_command("check"),
        settings.queue_command("list"),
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
