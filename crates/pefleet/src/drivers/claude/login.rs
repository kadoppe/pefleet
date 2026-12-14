//! Whether somebody is logged in to Claude Code.

use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::drivers::program::{End, Program};
use crate::drivers::{Login, Obstacle, Probe, json, reports};

/// `claude auth status` exists since 2.1.41. A version that does not know it would take the words for a request and
/// start to work. Until 2.1.324, the question itself could do harm, also without being cut off: it could end while a
/// login was being renewed, which was then lost, or leave a lock behind that held up the next session.
const OLDEST: [u32; 3] = [2, 1, 325];

/// The question may renew the login, and one that is cut off then could be lost. So it gets more time than others.
const PATIENCE: u32 = 3;

/// Variables that stand for a login
const KEYS: [&str; 4] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "ANTHROPIC_FEDERATION_RULE_ID",
];

/// An API key, a token, a program that prints a key, and another provider all count as a login there, also if the
/// settings of the directory have them. `args` are those that agents are started with. They are not passed on, because
/// one that takes several values would swallow the command.
///
/// The answer has an email address, so no message may contain any of it.
pub fn login(
    program: &Program,
    args: &[String],
    dir: &Path,
    main: Option<&Path>,
    probe: &Probe,
) -> Login {
    // Asked there too: some tools choose the version of a program by the directory.
    let said = program.outputs_in(dir, &["--version"], probe);
    let version = reports::version(&String::from_utf8_lossy(&said.out));
    if said.end == End::TimedOut {
        return Login::NoAnswer;
    }
    if said.end != End::Exited(0) || version.is_none_or(|version| version < OLDEST) {
        return Login::Unknown;
    }
    let patient = Probe {
        limit: probe.limit * PATIENCE,
        ..*probe
    };
    let said = program.outputs_in(dir, &["auth", "status"], &patient);
    if said.end == End::TimedOut {
        return Login::NoAnswer;
    }
    // The exit code says nothing more: 1 is also that of an unknown command.
    if !matches!(said.end, End::Exited(_)) {
        return Login::Unknown;
    }
    match json(&String::from_utf8_lossy(&said.out), "")["loggedIn"] {
        Value::Bool(true) => Login::Done,
        Value::Bool(false) if !may_have_key(args, dir, main) => Login::Missing(Obstacle {
            why: "nobody is logged in to Claude Code".into(),
            repair: format!(
                "run `{}` once in {}, log in there until it waits for your input, and leave it again. If you use an API key or another provider, set it up so that `claude auth status` knows it",
                program.path.to_string_lossy(),
                dir.display()
            ),
        }),
        _ => Login::Unknown,
    }
}

/// Could there be a key that `claude auth status` does not know of? It does not count one in the `env` of the settings
/// of a project, and it does not see the settings that only the agents get. In a linked worktree, Claude Code also reads
/// settings of the main checkout.
fn may_have_key(args: &[String], dir: &Path, main: Option<&Path>) -> bool {
    let own = |arg: &String| arg == "--settings" || arg.starts_with("--settings=");
    args.iter().any(own)
        || dir.ancestors().chain(main).any(|dir| {
            ["settings.json", "settings.local.json"].iter().any(|name| {
                let text = fs::read(dir.join(".claude").join(name)).unwrap_or_default();
                let settings: Value = serde_json::from_slice(&text).unwrap_or_default();
                KEYS.iter().any(|key| !settings["env"][key].is_null())
            })
        })
}
