//! One watcher poll per invocation. The grant is the person's answer to a
//! particular offer. The record only limits what that answer can still do.
mod evidence;

use super::{gh, merge, mergeable};
use crate::answer::{Answer, End};
use crate::git::{Git, local};
use crate::state::Receipt;
use crate::world::{Setting, World};
use crate::{card, follow, run, state};
use evidence::{Pull, oid};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};

const NAME: &str = "github/merge-stack";
const PEOPLE: &str = "PEFLEET_GITHUB_MERGE_REVIEWERS";
const METHOD: &str = "PEFLEET_GITHUB_MERGE_METHOD";
pub const SETTINGS: &[Setting] = &[(PEOPLE, ""), (METHOD, "")];

fn stop(reason: &str) -> End {
    End::Person(reason.as_bytes().to_vec())
}
fn later(reason: &str) -> End {
    End::Later(reason.into())
}
fn storage(_: std::io::Error) -> End {
    stop("Check the merge record before continuing")
}
fn text(value: Option<OsString>) -> Result<String, End> {
    value
        .and_then(|v| v.into_string().ok())
        .filter(|s| !s.is_empty() && !s.contains(char::is_control))
        .ok_or_else(|| stop("Missing goal identity"))
}

#[derive(PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Gate {
    goal: String,
    gate: String,
    since: u64,
    branch: String,
    commit: String,
    worktree: String,
    repo: String,
    base: String,
    home: String,
    target: String,
}

impl Gate {
    fn current(w: &World) -> Result<Self, End> {
        let goal = text(w.goal())?;
        let unavailable = || later("cannot verify the review gate");
        let out = run::output(&w.program()?, &["gates"]).map_err(|_| unavailable())?;
        if !out.succeeded() {
            return Err(unavailable());
        }
        let mut found = None;
        for line in out.out.split(|b| *b == b'\n').filter(|s| !s.is_empty()) {
            let v: Value = serde_json::from_slice(line).map_err(|_| unavailable())?;
            if v["goal"] == goal && found.replace(v).is_some() {
                return Err(unavailable());
            }
        }
        let row = found.ok_or_else(unavailable)?;
        let gate = Self {
            goal,
            gate: text(w.step())?,
            since: row["since"].as_u64().ok_or_else(unavailable)?,
            branch: text(w.own_branch())?,
            commit: text(w.step_commit())?,
            worktree: text(w.worktree())?,
            repo: text(w.repo())?,
            base: text(w.start())?,
            home: text(w.home())?,
            target: text(w.target())?,
        };
        if row["gate"] != gate.gate
            || row["branch"] != gate.branch
            || row["worktree"] != gate.worktree
            || row["commit"] != gate.commit
            || !oid(&gate.commit)
            || !oid(&gate.base)
            || row.get("paused_since") != Some(&Value::Null)
            || row["errand"] != false
        {
            return Err(unavailable());
        }
        Ok(gate)
    }
}

#[derive(PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    url: String,
    number: u64,
    branch: String,
    sha: String,
}

fn heads(w: &World, gate: &Gate) -> Result<Vec<Head>, End> {
    let wrong = || stop("check the stack order, repository and local commits");
    let prs = state::pull_requests(w)?.ok_or_else(wrong)?;
    if prs.is_empty() || prs.len() > follow::MOST {
        return Err(wrong());
    }
    let split = state::Split::of(w)?;
    let branches = if split.is_there() {
        let parts = split.segments().ok_or_else(wrong)?;
        let mut names = vec![];
        for part in parts {
            if part.base.branch() != Some(names.last().unwrap_or(&gate.target).as_str()) {
                return Err(wrong());
            }
            names.push(part.branch.clone().ok_or_else(wrong)?);
        }
        names
    } else {
        vec![gate.branch.clone()]
    };
    if branches.len() != prs.len() {
        return Err(wrong());
    }
    let remote = follow::stack_remote(&gate.repo, &prs[0].url)?.ok_or_else(wrong)?;
    let git = Git::of(&gate.repo);
    let mut numbers = HashSet::new();
    let mut names = HashSet::new();
    let mut entries = vec![];
    for (pr, branch) in prs.iter().zip(branches) {
        let number = pr
            .url
            .rsplit('/')
            .next()
            .and_then(|s| s.parse().ok())
            .ok_or_else(wrong)?;
        let sha = pr.commit.as_ref().filter(|s| oid(s)).ok_or_else(wrong)?;
        if follow::pull_request(&pr.url).as_ref() != Some(&remote)
            || merge::repository(&pr.url, number).is_none()
            || !numbers.insert(number)
            || !names.insert(branch.clone())
            || pr.branch != branch
            || branch == gate.target
            || !git
                .ask(&["check-ref-format", &format!("refs/heads/{branch}")])?
                .succeeded()
            || git.commit(&local(branch.as_ref()))?.as_ref() != Some(sha)
        {
            return Err(wrong());
        }
        entries.push(Head {
            url: pr.url.clone(),
            number,
            branch,
            sha: sha.clone(),
        });
    }
    let last = entries.last().ok_or_else(wrong)?;
    if git.commit(&local(gate.branch.as_ref()))?.as_ref() != Some(&gate.commit)
        || git.tree(gate.commit.as_ref())?.ok_or_else(wrong)?
            != git.tree(last.sha.as_ref())?.ok_or_else(wrong)?
    {
        return Err(wrong());
    }
    Ok(entries)
}

#[derive(PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    gate: Gate,
    heads: Vec<Head>,
    reviewers: Vec<String>,
    names: Vec<String>,
    repo_id: String,
    ids: Vec<String>,
    method: String,
}

struct Snapshot {
    plan: Plan,
    merged: Vec<String>,
    next: Option<Pull>,
}

fn snapshot(w: &World, gate: Gate) -> Result<Snapshot, End> {
    let heads = heads(w, &gate)?;
    let setting = w.setting(PEOPLE);
    let reviewers: Vec<_> = setting
        .to_str()
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    if reviewers.is_empty()
        || reviewers.len() > 100
        || reviewers.iter().collect::<HashSet<_>>().len() != reviewers.len()
        || reviewers.iter().any(|s| {
            s.len() > 128
                || !s
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_=-".contains(&c))
        })
    {
        return Err(stop(
            "Set PEFLEET_GITHUB_MERGE_REVIEWERS to the User IDs of trusted people",
        ));
    }
    let mut merged = vec![];
    let mut next = None;
    let mut ids = vec![];
    let mut details = None;
    let chosen = w.setting(METHOD);
    for (i, head) in heads.iter().enumerate() {
        let (p, names) = evidence::read(w, head, &reviewers)?;
        let method = p.method(chosen.to_str().unwrap_or("invalid"))?;
        let info = (p.repo()?.to_owned(), names, method);
        if details.as_ref().is_some_and(|d| d != &info) || ids.contains(&p.id) {
            return Err(stop("ambiguous stack identity"));
        }
        details = Some(info);
        ids.push(p.id.clone());
        match p.state.as_str() {
            "MERGED" if next.is_none() => merged.push(p.merged(&gate.target)?),
            "OPEN"
                if p.base_ref_name == gate.target
                    || (i > 0 && p.base_ref_name == heads[i - 1].branch) =>
            {
                if next.is_none() {
                    next = Some(p)
                }
            }
            _ => {
                return Err(stop(&format!(
                    "#{} is out of order, closed or has an unexpected base",
                    head.number
                )));
            }
        }
    }
    let (repo_id, names, method) = details.ok_or_else(|| stop("empty stack"))?;
    let plan = Plan {
        gate,
        heads,
        reviewers,
        names,
        repo_id,
        ids,
        method: method.into(),
    };
    Ok(Snapshot { plan, merged, next })
}

#[derive(Serialize, Deserialize)]
enum Phase {
    Offered,
    Armed,
    // Saved and synced BEFORE sending. No path from here to another submission of this entry.
    Reserved {
        index: usize,
        base: String,
        stacked: bool,
        uuid: Option<String>,
        halted: Option<String>,
    },
    Finished(String),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u8,
    plan: Plan,
    name: String,
    initial: usize,
    merged: Vec<String>,
    phase: Phase,
    answer: Option<u64>,
    waits: u8,
}

fn cards(w: &World, args: &[&str], body: &[u8]) -> Result<Vec<u8>, End> {
    let args: Vec<_> = args.iter().map(OsStr::new).collect();
    card::card(&w.program()?, &args, body).map_err(|_| later("cannot verify the inbox card"))
}
fn get(w: &World, args: &[&str]) -> Result<Value, End> {
    serde_json::from_slice(&cards(w, args, b"")?).map_err(|_| later("unreadable card"))
}

impl Record {
    fn offer(&self) -> Value {
        let p = &self.plan;
        let entries = p
            .heads
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let action = if i < self.initial {
                    "Already merged"
                } else {
                    "Allow"
                };
                format!("{action} {}@{} {}", h.number, h.sha, h.url)
            })
            .collect::<Vec<_>>()
            .join("\n");
        json!({
            "title":"Merge these commits in order when each is approved and green?",
            "about":format!("Goal {} at {}. Reviewers with write access: {}.",p.gate.goal,p.gate.gate,p.names.join(", ")),
            "decide":format!("Allow {} into {} at this gate, including after daemon restart. Each head needs a listed person's approval and passing checks. A changed head stops the stack.\n{entries}",p.method,p.gate.target),
            "recommend":"Check the changes and prerequisites first. Leave manual if any step needs you.",
            "unsure":"Only the head is pinned at GitHub. Reviews, checks and base can change after the last look. Pause the goal or send a correction to stop future requests. A sent request cannot be recalled.",
            "options":["Leave manual","Merge these commits when ready"],"yes":null
        })
    }

    fn card_state(&self, w: &World) -> Result<String, End> {
        let v = get(w, &["--state", &self.name])?;
        v["state"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| later("cannot read card state"))
    }

    fn consent(&self, w: &World) -> Result<u64, End> {
        let v = get(w, &["--take", &self.name, "--to", NAME])?;
        let at = v["at"].as_u64();
        if v["fit"] != "now"
            || v["name"] != self.name
            || v["with"] != self.plan.gate.goal
            || v["answer"] != "option"
            || v["option"] != 2
            || v["card"] != self.offer()
            || v["text"] != v["card"]["options"][1]
            || self.answer.is_some() && at != self.answer
        {
            return Err(stop("permission declined, changed or expired"));
        }
        at.ok_or_else(|| stop("missing answer time"))
    }

    fn report(&self, reason: &str) -> String {
        let n = self.merged.len();
        let total = self.plan.heads.len();
        let next = self
            .plan
            .heads
            .get(n)
            .map_or(String::new(), |h| format!(" #{}:", h.number));
        format!(
            "{n}/{total} merged, {} remaining.{next} {reason}",
            total - n
        )
    }

    fn finish(&mut self, w: &World, file: &Receipt, reason: &str) -> Result<Answer, End> {
        let mut report = self.report(reason);
        if !self.merged.is_empty() && state::says_something(w, "after-merge.md").unwrap_or(true) {
            report.push_str(" Check after-merge.md.");
        }
        self.phase = Phase::Finished(report.clone());
        file.save(self).map_err(storage)?;
        self.close(w, &report)
    }

    fn retire(&self, w: &World, report: &str) -> Result<(), End> {
        let status = self.card_state(w)?;
        if matches!(status.as_str(), "open" | "taken" | "answered") {
            if status == "answered" {
                let _ = self.consent(w);
            }
            cards(w, &["--close", &self.name, "--say", report], b"")?;
        }
        Ok(())
    }

    fn close(&self, w: &World, report: &str) -> Result<Answer, End> {
        self.retire(w, report)?;
        Err(stop(report))
    }

    fn poll(&mut self, w: &World, file: &Receipt, gate: Gate) -> Result<Answer, End> {
        let p = &self.plan;
        if gate != p.gate {
            return Err(stop("the gate changed"));
        }
        if let Phase::Reserved {
            index,
            uuid: Some(uuid),
            ..
        } = &self.phase
        {
            let h = p
                .heads
                .get(*index)
                .ok_or_else(|| stop("invalid reservation"))?;
            if !uuid
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
                || follow::pull_request(&h.url).is_none()
            {
                return Err(stop("invalid async receipt"));
            }
            let path = format!("{}/{uuid}", async_path(h)?);
            // The job can finish before the PR changes. Only the PR proves a merge.
            let _ = gh::rest_output(w, &h.url, None, &path, &[]);
        }
        let current = snapshot(w, gate)?;
        if current.plan != *p || !current.merged.starts_with(&self.merged) {
            return Err(stop("the permitted stack changed"));
        }
        if let Phase::Reserved { index, halted, .. } = &self.phase {
            if *index != self.merged.len() {
                return Err(stop("inconsistent reservation"));
            }
            if current.merged.len() == *index {
                return Err(later("Merge unconfirmed. Inspect GitHub. No resend."));
            }
            if let Some(why) = halted.clone() {
                self.merged = current.merged;
                return self.finish(w, file, &why);
            }
            self.phase = Phase::Armed;
        }
        let advanced = self.merged != current.merged;
        self.merged = current.merged;
        if advanced {
            self.waits = 0;
            file.save(self).map_err(storage)?;
        }
        let Some(pull) = current.next else {
            return self.finish(w, file, "All confirmed on GitHub.");
        };
        if state::says_something(w, "before-merge.md")? {
            return Err(stop("check before-merge.md first"));
        }
        if matches!(self.phase, Phase::Offered) {
            match self.card_state(w)?.as_str() {
                "open" => {
                    return Ok(Answer::Says(
                        self.report("Waiting for the inbox choice.").into_bytes(),
                    ));
                }
                "answered" | "taken" => {
                    self.answer = Some(self.consent(w)?);
                    self.phase = Phase::Armed;
                    self.waits = 0;
                    file.save(self).map_err(storage)?;
                    return Ok(Answer::Fine);
                }
                _ => return Err(stop("no active permission card")),
            }
        }
        self.consent(w)?;
        let i = self.merged.len();
        let h = &p.heads[i];
        if let Some(why) = pull.waiting(&p.gate.target, &p.reviewers)? {
            if self.waits > 0 {
                self.waits = 0;
                file.save(self).map_err(storage)?;
            }
            return Ok(Answer::Says(self.report(why).into_bytes()));
        }
        if advanced {
            return Ok(Answer::Says(
                self.report("Checking the next pull request on the next poll.")
                    .into_bytes(),
            ));
        }
        let g = &p.gate;
        if let Some(previous) = self.merged.last() {
            contains_previous(w, h, previous, &pull.base_ref_oid)?;
        }
        let question = mergeable::question(w, &g.repo, &g.branch, &g.target);
        match mergeable::follow_up(w, &question)? {
            mergeable::Next::Pull(url) if url == h.url => (),
            _ => return Err(later("the follower did not confirm this pull request")),
        }
        let (fresh, names) = evidence::read(w, h, &p.reviewers)?;
        if fresh.id != p.ids[i]
            || fresh.repo()? != p.repo_id
            || names != p.names
            || fresh.method(&p.method.to_ascii_lowercase())? != p.method
        {
            return Err(stop("identity or method changed"));
        }
        if fresh.base_ref_oid != pull.base_ref_oid || fresh.stacked()? != pull.stacked()? {
            return Err(later("base or merge route changed"));
        }
        if let Some(why) = fresh.waiting(&g.target, &p.reviewers)? {
            return Ok(Answer::Says(self.report(why).into_bytes()));
        }
        let may = mergeable::May {
            id: fresh.id.clone(),
            url: h.url.clone(),
            number: h.number,
            commit: h.sha.clone(),
            method: fresh.method(&p.method.to_ascii_lowercase())?,
            stacked: fresh.stacked()?,
            text: String::new(),
        };
        let path = async_path(h)?;
        self.consent(w)?;
        if heads(w, g)? != p.heads
            || Gate::current(w)? != *g
            || state::says_something(w, "before-merge.md")?
        {
            return Err(stop("gate or work changed"));
        }
        self.phase = Phase::Reserved {
            index: i,
            base: fresh.base_ref_oid,
            stacked: may.stacked,
            uuid: None,
            halted: None,
        };
        self.waits = 0;
        file.save(self).map_err(storage)?;
        w.may_change();
        if may.stacked {
            let out = merge::submit_async(w, &may, &path);
            if let Phase::Reserved { uuid, .. } = &mut self.phase {
                *uuid = merge::read_word(&out.out, "uuid");
                file.save(self).map_err(storage)?;
            }
        } else {
            merge::submit(w, &may);
        }
        Ok(Answer::Says(
            self.report("Checking the result on the next poll.")
                .into_bytes(),
        ))
    }
}

/// A consistent pair of base and default tips can still predate the lower merge.
fn contains_previous(w: &World, h: &Head, previous: &str, tip: &str) -> Result<(), End> {
    if previous == tip {
        return Ok(());
    }
    let repo = merge::repository(&h.url, h.number).ok_or_else(|| stop("invalid repository"))?;
    let path = format!("repos/{repo}/compare/{previous}...{tip}");
    let out = gh::rest_output(w, &h.url, None, &path, &[]);
    let missing = || later("cannot confirm the previous merge on the target");
    if !out.succeeded() {
        return Err(missing());
    }
    let answer: Value = serde_json::from_slice(&out.out).map_err(|_| missing())?;
    let last = answer["commits"].as_array().and_then(|items| items.last());
    if answer["status"] != "ahead"
        || answer["base_commit"]["sha"] != previous
        || answer["merge_base_commit"]["sha"] != previous
        || !last.is_some_and(|c| c["sha"] == tip)
    {
        return Err(missing());
    }
    Ok(())
}

fn async_path(h: &Head) -> Result<String, End> {
    let repo = merge::repository(&h.url, h.number).ok_or_else(|| stop("invalid repository"))?;
    Ok(format!("repos/{repo}/pulls/{}/merge-async", h.number))
}

fn start(w: &World, file: &Receipt, gate: Gate) -> Result<Answer, End> {
    if state::says_something(w, "before-merge.md")? {
        return Err(stop("check before-merge.md first"));
    }
    let Snapshot { plan, merged, next } = snapshot(w, gate)?;
    if next.is_none() {
        return Err(stop("Everything is already merged. Check after-merge.md."));
    }
    let name = state::stack_card_name().map_err(storage)?;
    let record = Record {
        version: 1,
        plan,
        name,
        initial: merged.len(),
        merged,
        answer: None,
        phase: Phase::Offered,
        waits: 0,
    };
    if record.card_state(w)? != "none" {
        return Err(stop("card name already used"));
    }
    file.save(&record).map_err(storage)?;
    let args = [
        record.name.as_str(),
        "--to",
        NAME,
        "--with",
        &record.plan.gate.goal,
        "--from",
        NAME,
        "-",
    ];
    w.may_change();
    cards(w, &args, record.offer().to_string().as_bytes()).map_err(|_| {
        stop("Cannot write the complete permission card. Check the stack and card limits.")
    })?;
    Err(stop(&record.report("Choose in pefleet inbox.")))
}

pub fn run(w: &World) -> Result<Answer, End> {
    if w.status().as_deref() != Some(OsStr::new("gate")) {
        return Ok(Answer::Fine);
    }
    let file = Receipt::for_stack(w, &text(w.goal())?)?;
    let gate = Gate::current(w)?;
    let Some(mut record) = file.read::<Record>().map_err(storage)? else {
        return start(w, &file, gate);
    };
    if record.version != 1
        || record.name.len() != 29
        || !record.name.starts_with("merge")
        || !record.name[5..].bytes().all(|b| b.is_ascii_hexdigit())
        || record.merged.len() > record.plan.heads.len()
        || record.initial > record.merged.len()
        || matches!(record.phase, Phase::Armed | Phase::Reserved { .. }) && record.answer.is_none()
    {
        return Err(stop(
            "Invalid merge record. Check GitHub and the goal state.",
        ));
    }
    if record.plan.gate != gate {
        if matches!(record.phase, Phase::Reserved { .. }) {
            return Err(stop(
                "Unconfirmed merge at an earlier gate. Inspect GitHub.",
            ));
        }
        record.retire(w, "This gate ended. No remaining permission.")?;
        return start(w, &file, gate);
    }
    if matches!(record.phase, Phase::Offered)
        && record.answer.is_none()
        && record.card_state(w)? == "none"
    {
        return start(w, &file, gate);
    }
    if let Phase::Finished(report) = &record.phase {
        return record.close(w, report);
    }
    match record.poll(w, &file, gate) {
        Ok(answer) => Ok(answer),
        Err(err) if matches!(record.phase, Phase::Finished(_)) => Err(err),
        Err(err) if matches!(record.phase, Phase::Reserved { .. }) => {
            if let Phase::Reserved { halted, .. } = &mut record.phase {
                if let End::Person(reason) = err {
                    *halted = Some(format!(
                        "Stopped. {}. Inspect GitHub. No resend.",
                        String::from_utf8_lossy(&reason)
                    ));
                }
                if let Some(reason) = halted.clone() {
                    file.save(&record).map_err(storage)?;
                    return Err(stop(&record.report(&reason)));
                }
            }
            Err(stop(
                &record.report("Cannot confirm merge. Inspect GitHub. No resend."),
            ))
        }
        Err(End::Later(why)) if record.waits < 2 => {
            record.waits += 1;
            file.save(&record).map_err(storage)?;
            Err(later(&record.report(&why)))
        }
        Err(e) => {
            let reason = match e {
                End::Person(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
                End::Later(why) => why,
                _ => "cannot verify merge conditions".into(),
            };
            record.finish(w, &file, &format!("Stopped. {reason}. Inspect GitHub."))
        }
    }
}
