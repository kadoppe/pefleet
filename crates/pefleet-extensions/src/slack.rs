//! Opt-in scheduled Slack intake. The provider never writes a queue or interprets
//! a message as a command. A separate program owns the question in inbox.
mod local;
mod reconcile;
mod rules;
mod search;
mod transport;

use crate::{
    answer::{Answer, End},
    run,
    world::World,
};
use rules::Source;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

type ResultOf<T> = Result<T, &'static str>;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn hash(v: &Value) -> String {
    format!("{:x}", Sha256::digest(v.to_string()))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Config {
    team: String,
    version: u8,
    user: String,
    host: String,
    #[serde(default)]
    node: PathBuf,
    channels: BTreeMap<String, Route>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Route {
    home: PathBuf,
    cwd: PathBuf,
    queue: String,
    repository: Option<String>,
}

struct Listener {
    dir: PathBuf,
    config: Config,
    program: PathBuf,
    fixture: bool,
    binding: String,
    generation: String,
    start: u64,
    stop: &'static std::sync::atomic::AtomicBool,
    token: std::cell::RefCell<Vec<u8>>,
}

#[derive(Deserialize, Serialize, Default)]
struct State {
    version: u8,
    key: String,
    serial: u64,
    #[serde(default)]
    scans: BTreeMap<String, search::Scan>,
    #[serde(default)]
    last_read: String,
    #[serde(default)]
    last_search: String,
    #[serde(skip)]
    deferred: BTreeMap<String, reconcile::Candidate>,
    pending: BTreeMap<String, Source>,
    open: BTreeMap<String, Offer>,
    decisions: BTreeMap<String, String>,
    drafts: BTreeMap<String, String>,
    last_check: u64,
    problem: String,
    ignored: BTreeMap<String, u64>,
}
#[derive(Deserialize, Serialize, Clone)]
struct Offer {
    name: String,
    channel: String,
    evidence: String,
    revision: String,
    reason: String,
    prepared: Option<String>,
    draft: Option<String>,
    sources: Vec<String>,
}

impl Listener {
    fn active(&self) -> bool {
        if self.stop.load(Ordering::Relaxed) {
            return false;
        }
        let Ok(a) = local::load::<Value>(&self.dir.join("enabled.json")) else {
            return false;
        };
        a["generation"] == self.generation
            && a["binding"] == self.binding
            && local::load::<Config>(&self.dir.join("config.json")).is_ok_and(|c| {
                local::mapping(&c, None, &self.program).as_ref() == Ok(&self.binding)
            })
    }
    fn store(&self, state: &State) -> ResultOf<()> {
        local::save(&self.dir.join("state.json"), state)
    }
    fn call(&self, q: &Route, args: &[&str], input: Value) -> ResultOf<Value> {
        let out = run::in_queue(
            self.program.as_os_str(),
            &q.cwd,
            &q.home,
            args,
            input.to_string().into_bytes(),
        )
        .map_err(|_| "pefleet unavailable")?;
        if !out.succeeded() {
            return Err("queue or card changed");
        }
        Ok(serde_json::from_slice(&out.out).unwrap_or_default())
    }
    fn action(&self, q: &Route, name: &str, mut request: Value) -> ResultOf<Value> {
        request["home"] = local::identity(&q.home)?;
        self.call(q, &["add", "--from-card", name], request)
    }
    fn process(&self, state: &mut State) -> ResultOf<()> {
        self.recover(state)?;
        self.dismissals(state)?;
        self.auth()?;
        self.resume(state)?;
        let scan = self.discover(state)?;
        let review = self.reconcile(state);
        review.and(if scan {
            Ok(())
        } else {
            Err("one or more sources unavailable")
        })
    }
}

pub fn run(w: &World) -> Result<Answer, End> {
    command(w)
        .map(|s| Answer::Says(s.into_bytes()))
        .map_err(|e| End::Broken(format!("mentions: {e}")))
}
fn command(w: &World) -> ResultOf<String> {
    let args = w.args();
    let op = args
        .first()
        .and_then(|a| a.to_str())
        .ok_or("enable, run, status, drafts, disable or repair")?;
    let sandbox = w
        .sandbox()
        .map(|d| d.canonicalize().map_err(|_| "sandbox"))
        .transpose()?;
    let dir = match &sandbox {
        Some(d) => d.join("mentions"),
        None => w
            .user_state()
            .or_else(|| w.user_home().map(|d| d.join(".local/state")))
            .ok_or("state directory")?
            .join("pefleet/mentions"),
    };
    if op == "status" && !dir.exists() {
        return Ok("disabled".into());
    }
    local::check(&dir, true)?;
    if !dir.is_absolute() || dir.canonicalize().ok() != Some(dir.clone()) {
        return Err("need canonical state directory");
    }
    let enabled = dir.join("enabled.json");
    let state_path = dir.join("state.json");
    let lock = dir.join("listener.lock");
    // An in-flight enable has to finish or fail before disable can claim success.
    let _activation = if matches!(op, "enable" | "disable") {
        Some(local::lock(&dir.join("activation.lock"))?)
    } else {
        None
    };
    if op == "disable" && enabled.exists() {
        let _guard = local::lock(&dir.join("commit.lock"))?;
        fs::remove_file(&enabled).map_err(|_| "cannot disable")?;
    }
    if op == "status" {
        let state = local::snapshot(&state_path)?;
        let mut status = format!(
            "enabled={} running={} pending={} open={} drafts={} last_check={} problem={} search=best-effort",
            enabled.is_file(),
            local::lock(&lock).is_err(),
            state.pending.len(),
            state.open.len(),
            state.drafts.len(),
            state.last_check,
            state.problem
        );
        if let Ok(a) = local::load::<Value>(&enabled) {
            status.push_str(&format!(
                " enabled_since={}",
                a["start"].as_u64().unwrap_or_default()
            ));
        }
        for (channel, scan) in state.scans {
            status.push_str(&format!(
                "\n{channel} attempt={} complete={} possible_gap={} blocked={} problem={}",
                scan.attempt, scan.complete, scan.gap, scan.blocked, scan.error
            ));
        }
        for method in [
            "auth.test",
            "conversations.info",
            "search.messages",
            "conversations.replies",
            "chat.getPermalink",
        ] {
            if let Ok(t) = local::load::<u64>(&dir.join(format!("retry-{method}.json"))) {
                status.push_str(&format!("\n{method} retry_at={t}"));
            }
        }
        return Ok(status);
    }
    if op == "drafts" {
        let state = local::snapshot(&state_path)?;
        return serde_json::to_string(&state.drafts).map_err(|_| "drafts");
    }
    let _running = match local::lock(&lock) {
        Ok(lock) => lock,
        Err(_) if op == "disable" => {
            return Ok("disabled, listener will retire pending cards".into());
        }
        Err(e) => return Err(e),
    };
    let config: Config = local::load(&dir.join("config.json"))?;
    if sandbox.is_none() && (!config.node.is_absolute() || !config.node.is_file()) {
        return Err("configure an absolute Node.js path");
    }
    let program = PathBuf::from(w.program().map_err(|_| "set PEFLEET_PROGRAM")?);
    let binding = local::mapping(&config, sandbox.as_deref(), &program)?;
    let fixture = sandbox.is_some();
    let mut state: State = if !state_path.exists()
        && op == "enable"
        && !enabled.exists()
        && !dir.join("initialized").exists()
    {
        let s = State {
            version: 2,
            key: local::secret()?,
            ..State::default()
        };
        local::save(&state_path, &s)?;
        local::save(&dir.join("initialized"), &true)?;
        s
    } else {
        local::load(&state_path)?
    };
    if state.version == 1 && !enabled.exists() && state.open.is_empty() && state.pending.is_empty()
    {
        state.version = 2;
    }
    if state.version != 2 || state.key.len() != 64 {
        return Err("restore state");
    }
    if op == "review" {
        let name = args
            .get(1)
            .and_then(|s| s.to_str())
            .ok_or("name the draft")?;
        let draft = state.drafts.get(name).ok_or("unknown draft")?;
        if args.get(2).is_some_and(|v| v == "--discard") {
            state.drafts.remove(name);
            local::save(&state_path, &state)?;
            return Ok("discarded, previous decisions retained".into());
        }
        return Ok(format!(
            "{draft}\nCompare existing goals and trusted issues. Only a separate reviewed add --from may start work."
        ));
    }
    let (generation, start) = if op == "enable" {
        if enabled.exists() || !state.open.is_empty() || !state.pending.is_empty() {
            return Err("disable and repair before enabling");
        }
        (local::secret()?, 0)
    } else if enabled.exists() {
        let a: Value = local::load(&enabled)?;
        if a["binding"] != binding {
            return Err("binding changed, disable first");
        }
        (
            rules::field(&a, "generation").into(),
            a["start"].as_u64().ok_or("activation")?,
        )
    } else {
        (String::new(), 0)
    };
    let mut l = Listener {
        config,
        dir,
        program,
        fixture,
        binding,
        generation,
        start,
        stop: run::listen(),
        token: Default::default(),
    };
    if op == "enable" {
        l.auth()?;
        for ch in l.config.channels.keys() {
            l.member(ch)?;
        }
        state.scans.clear();
        l.store(&state)?;
        l.start = l.clock() + u64::from(!l.fixture);
        local::save(
            &enabled,
            &json!({"binding":l.binding,"generation":l.generation,"start":l.start}),
        )?;
        return Ok("enabled, start the listener".into());
    }
    if !enabled.exists() {
        l.retire_all(&mut state, "Disabled. No new work.")?;
        state.pending.clear();
        l.store(&state)?;
        return Ok("disabled".into());
    }
    let once = op == "once" && l.fixture;
    if !once && op != "run" {
        return Err("use run, status, drafts or disable");
    }
    let signal = l.stop;
    while l.active() && !signal.load(Ordering::Relaxed) {
        let result = l.process(&mut state);
        state.last_check = l.clock();
        state.problem = result.err().unwrap_or_default().into();
        if matches!(result, Err("access" | "wrong installation")) {
            l.retire_all(&mut state, "Cannot verify access. Nothing added.")?;
        }
        l.store(&state)?;
        if once {
            if let Err(e) = result
                && !matches!(
                    e,
                    "access" | "wrong installation" | "rate" | "one or more sources unavailable"
                )
            {
                return Err(e);
            }
            break;
        }
        // A sandbox can advance the fixture clock one whole pass at a time.
        // Never let a change of input split the reads of a single pass.
        if l.fixture && l.dir.join("step").exists() {
            let done = l.dir.join("completed.json");
            local::save(&done, &state.last_check)?;
            let start = std::time::Instant::now();
            while done.exists() && enabled.exists() && !signal.load(Ordering::Relaxed) {
                if start.elapsed() > Duration::from_secs(30) {
                    return Err("fixture did not advance");
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            continue;
        }
        let seconds = if l.fixture { 1 } else { 15 };
        for _ in 0..seconds {
            if !enabled.exists() || signal.load(Ordering::Relaxed) {
                break;
            }
            std::thread::sleep(Duration::from_secs(1))
        }
    }
    if !enabled.exists() {
        l.retire_all(&mut state, "Disabled. No new work.")?;
        state.pending.clear();
        l.store(&state)?;
    }
    Ok("listener stopped".into())
}
