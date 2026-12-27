//! Opt-in Socket Mode intake. The provider never writes a queue or interprets
//! a message as a command. A separate program owns the question in inbox.
mod local;
mod reconcile;
mod rules;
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
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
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
    app: String,
    user: String,
    bot: String,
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
    fixture: Option<Value>,
    binding: String,
    generation: String,
    start: u64,
    ignored: std::sync::Mutex<BTreeMap<&'static str, u64>>,
}

#[derive(Deserialize, Serialize, Default)]
struct State {
    version: u8,
    key: String,
    serial: u64,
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
        let Ok(a) = local::load::<Value>(&self.dir.join("enabled.json")) else {
            return false;
        };
        a["generation"] == self.generation
            && a["binding"] == self.binding
            && local::load::<Config>(&self.dir.join("config.json")).is_ok_and(|c| {
                local::mapping(&c, None, &self.program).as_ref() == Ok(&self.binding)
            })
    }
    fn receive(&self, frame: &Value) -> ResultOf<()> {
        if self.fixture.is_none()
            && frame["payload"]["event_time"].as_u64().unwrap_or_default() < self.start
        {
            return Ok(());
        }
        if let Some((key, deleted)) = rules::removal(&self.config, frame) {
            // Ignore unrelated edits and deletes. The local index contains
            // only previously detected requests, never channel history.
            let pending: State = local::load(&self.dir.join("state.json"))?;
            if pending.pending.contains_key(&key) || self.waiting(&key)? {
                let name = format!("remove-{}-{key}-{deleted}.json", self.generation);
                local::save(&self.dir.join(name), &(key, deleted))?;
            }
            return Ok(());
        }
        let source = match rules::hint(&self.config, frame) {
            Ok(s) => s,
            Err(reason) => {
                let mut counts = self.ignored.lock().map_err(|_| "counter unavailable")?;
                *counts.entry(reason).or_default() += 1;
                return Ok(());
            }
        };
        let path = self.dir.join(format!(
            "hint-{}-{}-{}.json",
            self.generation,
            source.key(),
            &hash(&frame["payload"]["event_id"])[..16]
        ));
        local::save(&path, &source)
    }
    fn waiting(&self, key: &str) -> ResultOf<bool> {
        let prefixes = ["hint", "remove"].map(|kind| format!("{kind}-{}-{key}-", self.generation));
        for entry in fs::read_dir(&self.dir).map_err(|_| "directory")? {
            let entry = entry.map_err(|_| "directory")?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if prefixes.iter().any(|p| name.starts_with(p)) {
                return Ok(true);
            }
        }
        Ok(false)
    }
    fn store(&self, state: &State) -> ResultOf<()> {
        local::save(&self.dir.join("state.json"), state)
    }
    fn collect(&self, state: &mut State) -> ResultOf<()> {
        let mut files = vec![];
        let mut removed = vec![];
        for entry in fs::read_dir(&self.dir).map_err(|_| "directory")?.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("remove-") && name.ends_with(".json") {
                if name.starts_with(&format!("remove-{}-", self.generation)) {
                    removed.push(local::load::<(String, bool)>(&entry.path())?);
                }
                files.push(entry.path());
            }
            if name.starts_with("hint-") && name.ends_with(".json") {
                if name.starts_with(&format!("hint-{}-", self.generation)) {
                    let s: Source = local::load(&entry.path())?;
                    state.pending.insert(s.key(), s);
                }
                files.push(entry.path());
            }
        }
        for (key, deleted) in removed {
            state.pending.remove(&key);
            if deleted {
                state.decisions.insert(
                    hash(&json!([state.key, self.config.team, "deleted", key])),
                    "v1.source.deleted".into(),
                );
            }
        }
        state.pending.retain(|key, _| {
            !state.decisions.contains_key(&hash(&json!([
                state.key,
                self.config.team,
                "deleted",
                key
            ])))
        });
        self.store(state)?;
        for f in files {
            fs::remove_file(f).map_err(|_| "local cleanup")?;
        }
        Ok(())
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
        self.collect(state)?;
        if state.pending.is_empty() && state.open.is_empty() {
            return Ok(());
        }
        self.auth()?;
        self.reconcile(state)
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
        let state: State = local::load(&state_path)?;
        let stamp = |name: &str| local::load::<u64>(&dir.join(name)).unwrap_or_default();
        return Ok(format!(
            "enabled={} running={} pending={} open={} drafts={} last_check={} last_connection={} possible_gap={} retry_at={} problem={}",
            enabled.is_file(),
            local::lock(&lock).is_err(),
            state.pending.len(),
            state.open.len(),
            state.drafts.len(),
            state.last_check,
            stamp("connection.json"),
            stamp("gap.json"),
            stamp("retry.json"),
            state.problem
        ));
    }
    if op == "drafts" {
        let state: State = local::load(&state_path)?;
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
    let fixture = if sandbox.is_some() {
        Some(local::load(&dir.join("fixture.json"))?)
    } else {
        None
    };
    let mut state: State = if !state_path.exists()
        && op == "enable"
        && !enabled.exists()
        && !dir.join("initialized").exists()
    {
        let s = State {
            version: 1,
            key: local::secret()?,
            ..State::default()
        };
        local::save(&state_path, &s)?;
        local::save(&dir.join("initialized"), &true)?;
        s
    } else {
        local::load(&state_path)?
    };
    if state.version != 1 || state.key.len() != 64 {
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
        (local::secret()?, now())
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
    let l = Arc::new(Listener {
        config,
        dir,
        program,
        fixture,
        binding,
        generation,
        start,
        ignored: Default::default(),
    });
    if op == "enable" {
        l.auth()?;
        for ch in l.config.channels.keys() {
            l.member(ch)?
        }
        if l.fixture.is_none() {
            local::check(&l.dir.join("app.token"), false)?;
        }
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
    let once = op == "once" && l.fixture.is_some();
    if !once && op != "run" {
        return Err("use run, status, drafts or disable");
    }
    let stop = Arc::new(AtomicBool::new(false));
    let signal = run::listen();
    if l.fixture.is_none() {
        let reader = l.clone();
        let done = stop.clone();
        std::thread::spawn(move || transport::listen(reader, done));
    }
    while l.active() && !signal.load(Ordering::Relaxed) {
        if l.fixture.is_some() {
            let f: Value = local::load(&l.dir.join("fixture.json"))?;
            for event in f["events"].as_array().into_iter().flatten() {
                l.receive(event)?
            }
        }
        let retry = local::load::<u64>(&l.dir.join("retry.json")).unwrap_or_default();
        let result = if retry > now() {
            Err("rate")
        } else {
            l.process(&mut state)
        };
        state.last_check = now();
        for (reason, n) in
            std::mem::take(&mut *l.ignored.lock().map_err(|_| "counter unavailable")?)
        {
            *state.ignored.entry(format!("v1.{reason}")).or_default() += n;
        }
        state.problem = result.err().unwrap_or_default().into();
        if matches!(result, Err("access" | "wrong installation")) {
            l.retire_all(&mut state, "Cannot verify access. Nothing added.")?;
        }
        l.store(&state)?;
        if once {
            if let Err(e) = result
                && !matches!(e, "access" | "rate" | "one or more sources unavailable")
            {
                return Err(e);
            }
            break;
        }
        let seconds = if l.fixture.is_some() { 1 } else { 15 };
        for _ in 0..seconds {
            if !enabled.exists() || signal.load(Ordering::Relaxed) {
                break;
            }
            std::thread::sleep(Duration::from_secs(1))
        }
    }
    stop.store(true, Ordering::Relaxed);
    if !enabled.exists() {
        l.retire_all(&mut state, "Disabled. No new work.")?;
        state.pending.clear();
        l.store(&state)?;
    }
    Ok("listener stopped".into())
}
