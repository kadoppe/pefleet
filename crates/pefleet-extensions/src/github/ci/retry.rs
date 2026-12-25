//! A worker can explain a failure. Only the final PR check of that errand can spend a retry.
use super::{IGNORE, LONGEST, Live, RETRY, Verdict, gh, observe, short};
use crate::answer::{Answer, End};
use crate::git::{self, Git};
use crate::json::Object;
use crate::state::{self, CiState, PullRequest, Receipt};
use crate::world::World;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

fn person(why: impl Into<String>) -> End {
    End::Person(why.into().into_bytes())
}
fn wrong() -> End {
    person("Cannot verify the CI retry. Inspect the current jobs and base.")
}
fn storage(_: std::io::Error) -> End {
    person("Cannot verify the CI retry record. Check GitHub before retrying.")
}
fn now() -> Result<u64, End> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| wrong())?
        .as_secs())
}

fn plain(s: &str) -> bool {
    !s.trim().is_empty()
        && s.chars().count() <= 240
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}
// Watcher notes retain only 300 characters. Leave room for both failures.
fn excerpt(text: &str, max: usize) -> String {
    let mut chars = text.chars();
    let mut out = chars.by_ref().take(max).collect::<String>();
    if chars.next().is_some() {
        out.push('…')
    }
    out
}
fn sha(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn part(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(['-', '.'])
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn allowed(w: &World, target: &str) -> bool {
    let setting = w.setting(RETRY);
    let Some(entries) = setting.to_str() else {
        return false;
    };
    let mut found = false;
    for entry in entries.split_ascii_whitespace() {
        let fields: Vec<_> = entry.split('/').collect();
        if !matches!(fields.as_slice(),[h,o,r,n] if part(h)&&part(o)&&part(r)&&n.parse::<u64>().is_ok_and(|v|v>0&&v.to_string()==*n))
        {
            return false;
        }
        found |= entry.eq_ignore_ascii_case(target);
    }
    found
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Repo {
    host: String,
    name: String,
    number: u64,
}

impl Repo {
    fn parse(url: &str) -> Option<Self> {
        let path = url.strip_prefix("https://")?;
        let fields: Vec<_> = path.split('/').collect();
        let [host, owner, name, "pull", n] = fields.as_slice() else {
            return None;
        };
        let number = n.parse::<u64>().ok()?;
        if !part(host) || !part(owner) || !part(name) || number == 0 || number.to_string() != *n {
            return None;
        }
        Some(Self {
            host: host.to_ascii_lowercase(),
            name: format!("{owner}/{name}").to_ascii_lowercase(),
            number,
        })
    }
    fn local(&self) -> bool {
        let Ok(out) = Git::plain().read(&["remote", "get-url", "origin"]) else {
            return false;
        };
        let url = git::line(&out).to_ascii_lowercase();
        let url = url.strip_suffix(".git").unwrap_or(&url);
        let (host, name) = (&self.host, &self.name);
        url == format!("https://{host}/{name}")
            || url == format!("git@{host}:{name}")
            || url == format!("ssh://git@{host}/{name}")
    }
    fn get<T: serde::de::DeserializeOwned>(&self, w: &World, path: &str) -> Result<T, End> {
        let path = format!("repos/{}/{path}", self.name);
        let out = gh::call(w, &["api", "--hostname", &self.host, &path]).map_err(|_| wrong())?;
        serde_json::from_slice(&out).map_err(|_| wrong())
    }

    fn runs(&self, w: &World, head: &str) -> Result<Vec<Run>, End> {
        #[derive(Deserialize)]
        struct Runs {
            total_count: usize,
            workflow_runs: Vec<Run>,
        }
        let runs: Runs = self.get(w, &format!("actions/runs?head_sha={head}&per_page=100"))?;
        if runs.total_count != runs.workflow_runs.len() || runs.total_count > 100 {
            return Err(wrong());
        }
        Ok(runs.workflow_runs)
    }

    fn jobs(&self, w: &World, run: &Run) -> Result<Vec<Job>, End> {
        #[derive(Deserialize)]
        struct Jobs {
            total_count: usize,
            jobs: Vec<Job>,
        }
        let result: Jobs = self.get(
            w,
            &format!(
                "actions/runs/{}/attempts/{}/jobs?per_page=100",
                run.id, run.run_attempt
            ),
        )?;
        let jobs = result.jobs;
        if result.total_count != jobs.len() || !(1..=100).contains(&jobs.len()) {
            return Err(wrong());
        }
        for (i, j) in jobs.iter().enumerate() {
            if j.id == 0
                || j.run_id != run.id
                || j.run_attempt != run.run_attempt
                || j.head_sha != run.head_sha
                || j.status != "completed"
                || !plain(&j.name)
                || jobs[..i].iter().any(|x| x.id == j.id || x.name == j.name)
            {
                return Err(wrong());
            }
        }
        Ok(jobs)
    }

    fn check(&self, w: &World, job: &Job, node: &str) -> Result<(), End> {
        let suffix = format!("/repos/{}/check-runs/{}", self.name, job.id);
        if !job.check_run_url.to_ascii_lowercase().ends_with(&suffix) {
            return Err(wrong());
        }
        let path = format!("check-runs/{}", job.id);
        let check: Value = self.get(w, &path)?;
        if check["node_id"] != node || check["head_sha"] != job.head_sha {
            return Err(wrong());
        }
        let output = &check["output"];
        let count = output["annotations_count"].as_u64().ok_or_else(wrong)?;
        let mut evidence = output.to_string();
        if count > 0 {
            let annotations: Vec<Value> =
                self.get(w, &format!("{path}/annotations?per_page=100"))?;
            if count > 100
                || annotations.len() as u64 != count
                || annotations.iter().any(|a| !a["message"].is_string())
            {
                return Err(wrong());
            }
            evidence.push_str(&json!(annotations).to_string());
        }
        if limit(&evidence) {
            return Err(person("Check the account limits and permissions for CI."));
        }
        Ok(())
    }
}

fn limit(s: &str) -> bool {
    let lower = s.to_lowercase();
    [
        "billing",
        "payment",
        "account",
        "spending",
        "quota",
        "permission",
        "rate limit",
        "minutes limit",
        "budget",
        "credit",
        "usage limit",
    ]
    .iter()
    .any(|term| lower.contains(term))
}

#[derive(Deserialize, PartialEq)]
struct Identity {
    id: u64,
    full_name: String,
}
#[derive(Deserialize)]
struct Ref {
    sha: String,
    r#ref: String,
    repo: Identity,
}
#[derive(Deserialize)]
struct Pull {
    number: u64,
    state: String,
    head: Ref,
    base: Ref,
}
#[derive(Deserialize, PartialEq)]
struct Run {
    id: u64,
    node_id: String,
    workflow_id: u64,
    head_sha: String,
    head_branch: String,
    head_repository: Identity,
    repository: Identity,
    event: String,
    run_attempt: u64,
    status: String,
    conclusion: Option<String>,
    #[serde(default)]
    pull_requests: Vec<Value>,
}
#[derive(Deserialize)]
struct Job {
    id: u64,
    run_id: u64,
    run_attempt: u64,
    head_sha: String,
    name: String,
    check_run_url: String,
    status: String,
    conclusion: String,
    started_at: Option<String>,
    steps: Option<Vec<Value>>,
}
impl Job {
    fn failed_step(&self) -> Option<&str> {
        self.steps
            .as_ref()?
            .iter()
            .find(|s| s["conclusion"] == "failure")?["name"]
            .as_str()
            .filter(|s| plain(s))
    }
}
impl Run {
    fn matches(&self, head: &Ref) -> bool {
        self.id > 0
            && self.workflow_id > 0
            && self.run_attempt > 0
            && self.head_sha == head.sha
            && self.head_branch == head.r#ref
            && self.repository == head.repo
            && self.head_repository == head.repo
            && self.status == "completed"
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Target {
    repo: Repo,
    repo_id: u64,
    url: String,
    branch: String,
    head: String,
    base: String,
    base_branch: String,
    workflow: u64,
    event: String,
    run: u64,
    node: String,
    jobs: Vec<(u64, String)>,
}
impl Target {
    fn grant(&self) -> String {
        format!("{}/{}/{}", self.repo.host, self.repo.name, self.workflow)
    }
    fn current(&self, w: &World) -> Result<Run, End> {
        let run: Run = self.repo.get(w, &format!("actions/runs/{}", self.run))?;
        if run.id != self.run
            || (self.event == "pull_request"
                && !matches!(run.pull_requests.as_slice(),[pr] if
                pr["number"]==self.repo.number && pr["head"]["sha"]==self.head &&
                pr["head"]["ref"]==self.branch && pr["head"]["repo"]["id"]==self.repo_id &&
                pr["base"]["sha"]==self.base && pr["base"]["ref"]==self.base_branch &&
                pr["base"]["repo"]["id"]==self.repo_id))
            || run.node_id != self.node
            || run.workflow_id != self.workflow
            || run.event != self.event
            || run.repository.id != self.repo_id
            || !run
                .repository
                .full_name
                .eq_ignore_ascii_case(&self.repo.name)
            || run.head_repository != run.repository
            || run.head_sha != self.head
            || run.head_branch != self.branch
        {
            return Err(wrong());
        }
        Ok(run)
    }
    fn pull(&self, w: &World) -> Result<Pull, End> {
        let pull: Pull = self.repo.get(w, &format!("pulls/{}", self.repo.number))?;
        if pull.state != "open"
            || pull.number != self.repo.number
            || pull.head.repo != pull.base.repo
            || pull.head.repo.id != self.repo_id
            || !pull
                .head
                .repo
                .full_name
                .eq_ignore_ascii_case(&self.repo.name)
            || pull.head.sha != self.head
            || pull.head.r#ref != self.branch
            || pull.base.sha != self.base
            || pull.base.r#ref != self.base_branch
        {
            return Err(wrong());
        }
        Ok(pull)
    }
}

fn exactly_one<T>(mut iter: impl Iterator<Item = T>) -> Result<T, End> {
    let one = iter.next().ok_or_else(wrong)?;
    if iter.next().is_some() {
        return Err(wrong());
    }
    Ok(one)
}

/// Require a single candidate. Multiple runs on the same branch might include a newer one.
fn target(w: &World, live: &Live, branch: &str, repo: Repo, pull: &Pull) -> Result<Target, End> {
    let failed = || live.checks.iter().filter(|c| c.verdict == Verdict::Failed);
    let (node, _, event) = failed()
        .next()
        .and_then(|c| c.source.as_ref())
        .ok_or_else(wrong)?;
    let runs = repo.runs(w, &live.oid)?;
    let run = exactly_one(runs.iter().filter(|r| r.node_id == *node))?;
    if !run.matches(&pull.head)
        || run.event != *event
        || run.run_attempt != 1
        || run.conclusion.as_deref() != Some("failure")
        || !matches!(event.as_str(), "push" | "pull_request")
        || runs
            .iter()
            .filter(|r| {
                r.workflow_id == run.workflow_id && r.event == *event && r.head_branch == branch
            })
            .count()
            != 1
    {
        return Err(wrong());
    }
    let mut t = Target {
        repo,
        repo_id: pull.head.repo.id,
        url: live.url.clone(),
        branch: branch.into(),
        head: live.oid.to_string(),
        base: pull.base.sha.clone(),
        base_branch: pull.base.r#ref.clone(),
        workflow: run.workflow_id,
        event: event.clone(),
        run: run.id,
        node: node.clone(),
        jobs: vec![],
    };
    if !allowed(w, &t.grant()) || t.current(w)? != *run {
        return Err(wrong());
    }
    let bases = t.repo.runs(w, &t.base)?;
    let base = exactly_one(bases.iter().filter(|r| {
        r.workflow_id == run.workflow_id && r.event == "push" && r.head_branch == t.base_branch
    }))?;
    if !base.matches(&pull.base) || base.conclusion.as_deref() != Some("success") {
        return Err(person("Check CI on the base branch."));
    }
    let green = t.repo.jobs(w, base)?;
    for job in t.repo.jobs(w, run)? {
        if matches!(job.conclusion.as_str(), "success" | "skipped") {
            continue;
        }
        if job.conclusion != "failure"
            || !job.started_at.as_deref().is_some_and(plain)
            || job.failed_step().is_none_or(limit)
            || !green
                .iter()
                .any(|j| j.name == job.name && j.conclusion == "success")
        {
            return Err(wrong());
        }
        let c = exactly_one(failed().filter(|c| c.name == job.name))?;
        let (r, id, e) = c.source.as_ref().ok_or_else(wrong)?;
        if r != node || e != event || id.is_empty() {
            return Err(wrong());
        }
        t.repo.check(w, &job, id)?;
        t.jobs.push((job.id, job.name));
    }
    if t.jobs.len() != failed().count() {
        return Err(wrong());
    }
    t.jobs.sort();
    Ok(t)
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Evidence {
    goal: String,
    step: String,
    status: String,
    key: String,
    tip: String,
    ignore: String,
    stack: Vec<(String, String, String, String, String)>,
    target: Target,
}

fn local(branch: &str) -> Result<String, End> {
    Git::plain()
        .commit(&git::local(branch.as_ref()))?
        .ok_or_else(wrong)
}

fn evidence(w: &World, known: &[Object<PullRequest>], live: &[Live]) -> Result<Evidence, End> {
    let bad = exactly_one(live.iter().filter(|p| p.has(Verdict::Failed)))?;
    if live
        .iter()
        .any(|p| p.has(Verdict::Unknown) || p.has(Verdict::Running))
    {
        return Err(wrong());
    }
    let mut stack = vec![];
    let mut chosen = None;
    for pr in known.iter().filter(|pr| pr.state != "MERGED") {
        let observed = exactly_one(live.iter().filter(|p| p.url == pr.url))?;
        let repo = Repo::parse(&pr.url).ok_or_else(wrong)?;
        let head = local(&pr.branch)?;
        if !repo.local()
            || !sha(&head)
            || head != *observed.oid
            || pr.commit.as_ref() != Some(&head)
        {
            return Err(wrong());
        }
        let pull: Pull = repo.get(w, &format!("pulls/{}", repo.number))?;
        if pull.state != "open"
            || pull.number != repo.number
            || pull.head.repo != pull.base.repo
            || pull.head.repo.id == 0
            || !pull.head.repo.full_name.eq_ignore_ascii_case(&repo.name)
            || pull.head.sha != head
            || pull.head.r#ref != pr.branch
            || !sha(&pull.base.sha)
            || pull.base.sha == head
        {
            return Err(wrong());
        }
        if pr.url == bad.url {
            chosen = Some(target(w, bad, &pr.branch, repo, &pull)?)
        }
        stack.push((
            pr.url.clone(),
            pr.branch.clone(),
            head,
            pull.base.r#ref,
            pull.base.sha,
        ));
    }
    Ok(Evidence {
        goal: w
            .goal()
            .and_then(|g| g.into_string().ok())
            .ok_or_else(wrong)?,
        step: w
            .step()
            .and_then(|g| g.into_string().ok())
            .ok_or_else(wrong)?,
        status: w
            .status()
            .and_then(|g| g.into_string().ok())
            .ok_or_else(wrong)?,
        key: format!("ci:{}", short(&bad.oid)),
        tip: local(&w.branch()?)?,
        ignore: w.setting(IGNORE).into_string().map_err(|_| wrong())?,
        stack,
        target: chosen.ok_or_else(wrong)?,
    })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Offer {
    id: String,
    evidence: Evidence,
}

fn active(w: &World, state: &CiState, e: &Evidence, id: Option<&str>) -> bool {
    let Some(goal) = state.current() else {
        return false;
    };
    let Some(steps) = goal["steps"].as_array() else {
        return false;
    };
    let Some(index) = goal["step"].as_u64() else {
        return false;
    };
    let gate = match e.status.as_str() {
        "gate" => steps.get(index as usize),
        "done" => steps
            .iter()
            .take((index as usize).saturating_add(1))
            .rfind(|s| s["type"] == "gate"),
        _ => None,
    };
    let Some(gate) = gate else { return false };
    let Some((last, previous)) = gate["watch_checks"]
        .as_array()
        .and_then(|checks| checks.split_last())
    else {
        return false;
    };
    if last != "github/pr"
        || previous
            .iter()
            .any(|c| c == "github/pr" || c["run"] == "github/pr")
    {
        return false;
    }
    if goal["status"] != e.status
        || goal["id"] != e.goal
        || gate["name"] != e.step
        || gate["type"] != "gate"
        || !w
            .worktree()
            .is_some_and(|p| goal["worktree"].as_str().is_some_and(|v| p == v))
        || !w
            .own_branch()
            .is_some_and(|p| goal["branch"].as_str().is_some_and(|v| p == v))
        || !gate["watch"]
            .as_array()
            .is_some_and(|a| a.contains(&json!("github/ci")))
    {
        return false;
    }
    let err = &goal["errand"];
    let Some(id) = id else {
        return err.is_null()
            && !goal["errands"]
                .as_array()
                .is_some_and(|history| history.iter().any(|item| item["key"] == e.key));
    };
    let check = &goal["check_run"];
    err["watcher"] == "github/ci"
        && err["key"] == e.key
        && w.errand_key() == e.key
        && w.step_started().is_ok_and(|at| at > 0 && err["at"] == at)
        && err["text"]
            .as_str()
            .is_some_and(|s| s.contains(&format!("answer-{id}.json")))
        && check["phase"] == "running"
        && check["index"] == previous.len()
        && check["stuck"] != true
        && check["cancelled"] != true
        && check["name"] == "github/pr"
        && goal["token"].is_string()
        && check["token"] == goal["token"]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    version: u8,
    offer: String,
    head: String,
    base: String,
    run: u64,
    attempt: u64,
    base_passed: bool,
    account_limit: bool,
    jobs: Vec<Reason>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reason {
    id: u64,
    name: String,
    cause: String,
    reason: String,
}

impl Offer {
    fn reason(&self, bytes: &[u8]) -> Result<String, End> {
        let mut report: Report = serde_json::from_slice(bytes).map_err(|_| wrong())?;
        let t = &self.evidence.target;
        if report.version != 1
            || report.offer != self.id
            || report.head != t.head
            || report.base != t.base
            || report.run != t.run
            || report.attempt != 1
            || !report.base_passed
            || report.account_limit
            || report.jobs.len() != t.jobs.len()
            || report.jobs.is_empty()
        {
            return Err(wrong());
        }
        report.jobs.sort_by_key(|j| j.id);
        let mut reasons = vec![];
        for (job, (id, name)) in report.jobs.iter().zip(&t.jobs) {
            if job.id != *id
                || job.name != *name
                || !matches!(job.cause.as_str(), "network" | "flaky_test")
                || !plain(&job.reason)
                || job.reason.trim().eq_ignore_ascii_case("REPLACE")
                || limit(&job.reason)
            {
                return Err(wrong());
            }
            reasons.push(format!("{} ({name})", job.reason));
        }
        let reason = reasons.join(", ");
        if reason.len() > 1500 {
            return Err(wrong());
        }
        Ok(reason)
    }
    fn instructions(&self, state: &CiState) -> String {
        let t = &self.evidence.target;
        let jobs: Vec<_> = t
            .jobs
            .iter()
            .map(|(id, name)| json!({"id":id,"name":name,"cause":"network","reason":"REPLACE"}))
            .collect();
        let form = json!({"version":1,"offer":self.id,"head":t.head,"base":t.base,"run":t.run,"attempt":1,"base_passed":true,"account_limit":false,"jobs":jobs});
        format!(
            "Never rerun CI yourself. Ask for a human decision for base failures, account limits, permissions or any doubt. Only if every failed job is unrelated, the base passed and no limit applies, skip steps 4 and 5. Do not edit code, commit or push. Write this JSON to {} and declare completion. For each job set cause to network (transient download) or flaky_test (unaffected test passed locally). Replace REPLACE with the evidence in one line up to 240 characters, 1500 bytes total including names. No secrets or raw logs.\n{form}",
            state.answer_path(&self.id).display()
        )
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
enum Outcome {
    Reserved,
    Accepted,
    Passed,
    Uncertain,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    offer: String,
    goal: String,
    target: Target,
    reason: String,
    at: u64,
    polls: u8,
    outcome: Outcome,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    version: u8,
    records: Vec<Record>,
}
impl Ledger {
    fn load(file: &Receipt, fresh: bool) -> Result<Self, End> {
        if fresh {
            let empty = Self {
                version: 1,
                records: vec![],
            };
            file.save(&empty).map_err(storage)?;
            return Ok(empty);
        }
        let ledger: Self = file.read().map_err(storage)?.ok_or_else(wrong)?;
        if ledger.version != 1
            || ledger.records.len() > 1024
            || ledger.records.iter().any(|r| {
                let t = &r.target;
                Repo::parse(&t.url).as_ref() != Some(&t.repo)
                    || !sha(&t.head)
                    || t.run == 0
                    || t.repo_id == 0
                    || r.reason.is_empty()
                    || r.reason.len() > 1500
            })
        {
            return Err(wrong());
        }
        Ok(ledger)
    }
    fn used(&self, t: &Target) -> Option<&Record> {
        self.records.iter().find(|r| {
            r.target.repo.host == t.repo.host
                && r.target.repo_id == t.repo_id
                && r.target.head == t.head
        })
    }
}

pub(super) fn offer(
    w: &World,
    known: &[Object<PullRequest>],
    live: &[Live],
    text: &mut String,
) -> Result<(), End> {
    // A normal repair remains possible even when there is too little evidence to offer a retry.
    let Ok(e) = evidence(w, known, live) else {
        return Ok(());
    };
    let state = CiState::of(w)?;
    if !active(w, &state, &e, None) {
        return Ok(());
    }
    let (file, fresh) = state.ledger(true)?.ok_or_else(wrong)?;
    let ledger = Ledger::load(&file, fresh)?;
    if ledger.records.len() >= 1024 || ledger.used(&e.target).is_some() {
        return Err(person("CI retry allowance used. Check the run manually."));
    }
    let slot = state.offer(true)?.ok_or_else(wrong)?;
    let old: Option<Offer> = slot.read().map_err(storage)?;
    let id = if let Some(old) = old {
        if !part(&old.id) {
            return Err(wrong());
        }
        if old.evidence == e {
            old.id
        } else {
            state.discard(&old.id)?;
            state::offer_id().map_err(storage)?
        }
    } else {
        state::offer_id().map_err(storage)?
    };
    let offer = Offer { id, evidence: e };
    let request = text.replacen(super::ASK, &offer.instructions(&state), 1);
    if request.chars().count() <= LONGEST && !request.contains(" more\n") {
        slot.save(&offer).map_err(storage)?;
        *text = request;
    }
    Ok(())
}

pub(in crate::github) fn dispatch(w: &World) -> Result<Answer, End> {
    let Ok(state) = CiState::of(w) else {
        return Ok(Answer::Fine);
    };
    let Some(slot) = state.offer(false)? else {
        return Ok(Answer::Fine);
    };
    let offer: Offer = slot.read().map_err(storage)?.ok_or_else(wrong)?;
    if !part(&offer.id) {
        return Err(wrong());
    }
    let e = &offer.evidence;
    if e.key != w.errand_key() {
        return Ok(Answer::Fine);
    }
    let Some(bytes) = state.answer(&offer.id)? else {
        if active(w, &state, e, Some(&offer.id)) && local(&e.target.branch)? == e.target.head {
            return Err(person("No CI answer or new commit. Check the failed jobs."));
        }
        return Ok(Answer::Fine);
    };
    let reason = offer.reason(&bytes)?;
    let t = &e.target;
    if !allowed(w, &t.grant()) || !active(w, &state, e, Some(&offer.id)) {
        return Err(wrong());
    }
    let (file, _) = state.ledger(false)?.ok_or_else(wrong)?;
    let mut ledger = Ledger::load(&file, false)?;
    let message = format!(
        "Requested retry for {} {} run {}: {reason}",
        t.url, t.head, t.run
    );
    if let Some(old) = ledger.used(t) {
        if old.offer == offer.id
            && old.target == *t
            && old.reason == reason
            && old.outcome == Outcome::Accepted
        {
            return Ok(Answer::Says(message.into_bytes()));
        }
        return Err(person(
            "CI retry already reserved. Inspect GitHub before retrying.",
        ));
    }
    if ledger.records.len() >= 1024 {
        return Err(person("CI retry records full. Check GitHub."));
    }
    let known = state::pull_requests(w)?.ok_or_else(wrong)?;
    let live = observe(w, &known).map_err(|_| wrong())?;
    if evidence(w, &known, &live)? != *e {
        return Err(wrong());
    }
    let record = Record {
        offer: offer.id.clone(),
        goal: e.goal.clone(),
        target: t.clone(),
        reason,
        at: now()?,
        polls: 0,
        outcome: Outcome::Reserved,
    };
    ledger.records.push(record);
    file.save(&ledger).map_err(storage)?;
    let last = ledger.records.last_mut().ok_or_else(wrong)?;
    let t = &last.target;
    let runs = t.repo.runs(w, &t.head)?;
    let latest = exactly_one(runs.iter().filter(|r| {
        r.workflow_id == t.workflow && r.event == t.event && r.head_branch == t.branch
    }))?;
    let run = t.current(w)?;
    t.pull(w)?;
    if latest != &run
        || run.run_attempt != 1
        || run.status != "completed"
        || run.conclusion.as_deref() != Some("failure")
        || local(&t.branch)? != t.head
        || local(&w.branch()?)? != e.tip
        || !active(w, &state, e, Some(&offer.id))
        || state.answer(&offer.id)?.as_ref() != Some(&bytes)
    {
        return Err(wrong());
    }
    w.may_change();
    let path = format!(
        "repos/{}/actions/runs/{}/rerun-failed-jobs",
        t.repo.name, t.run
    );
    let reply = gh::rest_output(w, &t.url, Some("POST"), &path, &[]);
    let accepted = reply.succeeded()
        && serde_json::from_slice::<Value>(&reply.out).is_ok_and(|v| v == json!({}));
    last.outcome = if accepted {
        Outcome::Accepted
    } else {
        Outcome::Uncertain
    };
    file.save(&ledger).map_err(storage)?;
    if !accepted {
        return Err(person(
            "CI retry unconfirmed. Check GitHub before doing anything by hand.",
        ));
    }
    Ok(Answer::Says(message.into_bytes()))
}

/// A failed rollup read must not hide a retry indefinitely.
pub(super) fn unavailable(w: &World, error: End) -> End {
    let Ok(state) = CiState::of(w) else {
        return error;
    };
    let pending = || -> Result<(), End> {
        let Some((file, _)) = state.ledger(false)? else {
            return Ok(());
        };
        let ledger = Ledger::load(&file, false)?;
        if let Some(record) = ledger.records.iter().find(|r| {
            r.outcome != Outcome::Passed
                && w.goal().is_some_and(|g| g == r.goal.as_str())
                && local(&r.target.branch).is_ok_and(|head| head == r.target.head)
        }) {
            return Err(person(format!(
                "Cannot verify checks after retry of run {}. First failure: {}",
                record.target.run, record.reason
            )));
        }
        Ok(())
    };
    pending().err().unwrap_or(error)
}

pub(super) fn follow(w: &World, live: &[Live]) -> Result<(), End> {
    let Ok(state) = CiState::of(w) else {
        return Ok(());
    };
    let Some((file, _)) = state.ledger(false)? else {
        return Ok(());
    };
    let mut ledger = Ledger::load(&file, false)?;
    for i in 0..ledger.records.len() {
        let record = &mut ledger.records[i];
        let t = &record.target;
        let Some(pr) = live.iter().find(|p| {
            *p.oid == t.head
                && Repo::parse(&p.url)
                    .is_some_and(|r| r.host == t.repo.host && r.name == t.repo.name)
        }) else {
            continue;
        };
        let again = |why: &str| {
            person(format!(
                "First failure: {}. Now: {}. Run {} on {}\nFirst: {}\nNow: {why}",
                excerpt(&record.reason, 110),
                excerpt(why, 110),
                t.run,
                t.url,
                record.reason
            ))
        };
        match record.outcome {
            Outcome::Passed if pr.has(Verdict::Failed) => {
                return Err(again("another check failed on this commit"));
            }
            Outcome::Passed => continue,
            Outcome::Reserved | Outcome::Uncertain => {
                return Err(again("retry unconfirmed, inspect GitHub"));
            }
            Outcome::Accepted => {}
        }
        let run = t.current(w).map_err(|_| again("cannot verify the retry"))?;
        let waiting = || End::Later(format!("Waiting for CI retry of run {}", run.id));
        if run.run_attempt == 2 && run.status == "completed" {
            if run.conclusion.as_deref() != Some("success") {
                let jobs = t
                    .repo
                    .jobs(w, &run)
                    .map_err(|_| again("retry failed, job details unavailable"))?;
                let reasons = jobs
                    .iter()
                    .filter(|j| !matches!(j.conclusion.as_str(), "success" | "skipped"))
                    .map(|j| {
                        format!(
                            "{} ({}, {})",
                            excerpt(&j.name, 35),
                            excerpt(&j.conclusion, 15),
                            j.failed_step().unwrap_or("cause unknown")
                        )
                    })
                    .collect::<Vec<_>>();
                if reasons.is_empty() {
                    return Err(again("retry did not succeed, cause unknown"));
                }
                return Err(again(&reasons.join(", ")));
            }
            if pr.has(Verdict::Failed)
                || pr.has(Verdict::Unknown)
                || !t.jobs.iter().all(|(_, name)| {
                    pr.checks
                        .iter()
                        .any(|c| c.name == *name && c.success.as_ref() == Some(&t.node))
                })
            {
                return Err(again("checks disagree with the successful retry"));
            }
            record.outcome = Outcome::Passed;
            file.save(&ledger).map_err(storage)?;
            continue;
        }
        if now()?.checked_sub(record.at).is_none_or(|age| age >= 86400) {
            return Err(again("retry timed out"));
        }
        if run.run_attempt == 1
            && run.status == "completed"
            && run.conclusion.as_deref() == Some("failure")
            && record.polls < 2
        {
            record.polls += 1;
            file.save(&ledger).map_err(storage)?;
            return Err(waiting());
        }
        if run.run_attempt == 2
            && matches!(
                run.status.as_str(),
                "queued" | "in_progress" | "waiting" | "pending" | "requested"
            )
        {
            return Err(waiting());
        }
        return Err(again("cannot confirm a second attempt"));
    }
    Ok(())
}
