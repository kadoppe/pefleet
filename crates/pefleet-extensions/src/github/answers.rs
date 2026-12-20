//! Check: for `watch_checks`, what the worker has made of an errand from `github/comments`. Put it before `github/pr`, which
//! would tell a worker that should only propose to push its commits.
//!
//! After an errand that proposes, each proposal becomes a card. After one that carries out, the replies are posted that the
//! person has read. Workers can change every file that they have got, so only what the key of the errand proves counts.
//!
//! The files are those of `github/proposal`, and copies of the old scripts read and write them too. So they stay values of
//! JSON, and are made as the scripts made them with jq.

use std::ffi::OsStr;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use serde_json::{Map, Value, json};

use super::open_comments;
use super::proposal::{self, Step};
use crate::answer::{Answer, End};
use crate::card;
use crate::git::{Git, line, local};
use crate::jq::{self, get, is_true, same, text, tsv};
use crate::state;
use crate::world::World;

pub const CHANGES: &str = proposal::CHANGES;

/// Seconds after which the rest is left to `github/comments`
const LIMIT: u64 = 40;

/// The most characters of a card, of the 4,000 that pefleet takes
const CARD: i64 = 3900;

/// What the worker is told, and the person in the card, if somebody has answered the card in the meantime
const UNUSED_CHANGE: &str = "The change that you had decided is pushed already, in HEAD. Its reply was not posted, because there is a newer comment.";
const UNUSED: &str = "You had answered the card before this one. That answer was not used, because there is a newer comment.";

pub fn run(world: &World) -> Result<Answer, End> {
    let key = world.errand_key();
    let proposes = key.starts_with("comments-propose:");
    if !proposes && !key.starts_with("comments-do:") {
        return Ok(Answer::Fine);
    }
    let mut answers = Answers::new(world, key)?;
    let done = match proposes {
        true => answers.proposed(),
        false => answers.carried(),
    };
    let said = std::mem::take(&mut answers.said);
    match done {
        Ok(Some(fix)) => Ok(Answer::Fix(fix)),
        Ok(None) if said.is_empty() => Ok(Answer::Fine),
        Ok(None) => Ok(Answer::Says(said[..said.len() - 1].to_vec())),
        Err(end) => {
            // What github/proposal has said so far is heard all the same.
            use std::io::Write;
            let _ = std::io::stdout().write_all(&said);
            Err(end)
        }
    }
}

/// The comments on GitHub, with the branch of each pull request as the goal knows it
type Live = Vec<Value>;

struct Answers<'a> {
    world: &'a World,
    key: String,
    goal: String,
    state: PathBuf,
    proposals: PathBuf,
    started: Instant,
    git: Git,
    /// What github/proposal has printed, which this prints too
    said: Vec<u8>,
    live: Live,
}

impl<'a> Answers<'a> {
    fn new(world: &'a World, key: String) -> Result<Self, End> {
        let goal = world
            .goal()
            .ok_or_else(|| End::Broken("PEFLEET_GOAL_ID is not set".into()))?;
        Ok(Answers {
            world,
            key,
            goal: goal.to_string_lossy().into(),
            state: world.state()?,
            proposals: state::proposals(world)?,
            started: Instant::now(),
            git: Git::plain(),
            said: vec![],
            live: vec![],
        })
    }

    fn goal_file(&self) -> PathBuf {
        self.proposals
            .join("goals")
            .join(format!("{}.json", self.goal))
    }

    fn has_time(&self) -> bool {
        self.started.elapsed().as_secs() < LIMIT
    }

    /// What is not asked here, github/comments asks at its next look.
    fn asks(&mut self, name: &str) {
        if self.has_time() {
            let asked = proposal::step(self.world, name, Step::Ask);
            self.heard(asked);
        }
    }

    /// Print what github/proposal says, as it did as a program of its own.
    fn heard(&mut self, said: Result<(), End>) {
        match said {
            Ok(()) | Err(End::No) => {}
            Err(End::Person(text)) => {
                self.said.extend(text);
                self.said.push(b'\n');
            }
            Err(End::Later(text)) => {
                self.said.extend(text.as_bytes());
                self.said.push(b'\n');
            }
            Err(End::Unanswered(why)) => {
                use std::io::Write;
                let _ = std::io::stderr().write_all(why.as_bytes());
            }
            Err(End::Broken(why)) => crate::answer::tell(&why),
        }
    }

    /// The worker could still write to its file, so what is checked here is a copy.
    fn copy(&self, name: &str) -> (PathBuf, Vec<u8>) {
        let written = self.state.join(name);
        let copy = fs::read(&written).unwrap_or_default();
        (written, copy)
    }

    /// Put what is on GitHub now into `live`, one pull request after the other.
    fn look(&mut self, list: &[(String, String)]) -> Result<(), End> {
        self.live.clear();
        for (url, branch) in list {
            if url.is_empty() {
                continue;
            }
            let mut one = match open_comments::read(&open_comments::world(), url) {
                Ok(one) => one,
                Err(End::No) => return Err(End::Broken(String::new())),
                Err(end) => return Err(end),
            };
            let one_of = one
                .as_object_mut()
                .ok_or_else(|| End::Broken("github/open-comments has said no object".into()))?;
            one_of.insert("branch".into(), json!(branch));
            self.live.push(one);
        }
        Ok(())
    }

    /// The open pull request with this number, of those in `live`
    fn open_pr(&self, number: &Value) -> Option<&Value> {
        let is_open =
            |pr: &&Value| same(get(pr, &["number"]), number) && get(pr, &["state"]) == "OPEN";
        self.live.iter().find(is_open)
    }

    /// The local branches of the pull requests, so that a later commit can be told from an earlier one
    fn heads(&self) -> Value {
        let mut heads = Map::new();
        for pr in &self.live {
            if get(pr, &["state"]) == "OPEN" {
                let branch = match get(pr, &["branch"]) {
                    Value::String(branch) => branch.clone(),
                    other => text(other),
                };
                heads.insert(branch, get(pr, &["head"]).clone());
            }
        }
        Value::Object(heads)
    }

    /// The commit of a local branch, or nothing
    fn local(&self, branch: &str) -> String {
        let said = self.git.ask(&[
            OsStr::new("rev-parse"),
            OsStr::new("-q"),
            OsStr::new("--verify"),
            &local(OsStr::new(branch)),
        ]);
        match said {
            Ok(said) if said.succeeded() => line(&said.out),
            _ => String::new(),
        }
    }

    fn is_ancestor(&self, earlier: &str, later: &str) -> bool {
        let said = self
            .git
            .ask(&["merge-base", "--is-ancestor", earlier, later]);
        said.is_ok_and(|said| said.code == Some(0))
    }

    /// What git calls these bytes, cut as the keys have it
    fn hash(&self, bytes: &[u8]) -> Result<String, End> {
        Ok(jq::first(&self.git.hash(bytes)?, 20))
    }

    /// The name of the card about a thread
    fn name(&self, pr: &str, id: &str) -> Result<String, End> {
        let hash = self.git.hash(format!("{}\n{id}", self.goal).as_bytes())?;
        Ok(format!("pr{pr}-{}", jq::first(&hash, 8)))
    }

    fn file_of(&self, name: &str) -> PathBuf {
        self.proposals.join(format!("{name}.json"))
    }

    /// Write the file of a thread, from what it says and the one that was there
    fn write(
        &self,
        name: &str,
        pr: &Value,
        thread: &Value,
        says: impl FnOnce(&Value) -> Option<Map<String, Value>>,
    ) -> Result<(), End> {
        let path = self.file_of(name);
        let old = match path.exists() {
            true => {
                let read = fs::read(&path).ok();
                let first = read
                    .and_then(|read| documents(&read))
                    .map(|all| all.into_iter().next().unwrap_or_default());
                first.ok_or_else(|| End::Broken(format!("cannot read {}", path.display())))?
            }
            false => Value::Null,
        };
        let heads = self.heads();
        let made = (|| {
            let file = file(pr, thread, &old, &self.key, &self.goal, name, heads)?;
            Some(jq::merged(file, says(&old)?))
        })();
        let made = made.ok_or_else(|| End::Broken(format!("cannot write {}", path.display())))?;
        state::write_document(&path, &Value::Object(made))
    }

    /// Change a file of a card as the scripts did, all of it or nothing
    fn store(
        &self,
        path: &std::path::Path,
        change: impl FnOnce(&mut Value) -> Option<()>,
    ) -> Result<(), End> {
        let cannot = || End::Broken(format!("cannot write {}", path.display()));
        let mut file = state::document(path).ok_or_else(cannot)?;
        change(&mut file).ok_or_else(cannot)?;
        state::write_document(path, &file)
    }

    // --- After an errand that proposes ---

    /// What the worker has to complete, if anything
    fn proposed(&mut self) -> Result<Option<String>, End> {
        let ids_path = self.state.join("pr-comments.json");
        let changed = || End::Broken("pr-comments.json was changed".into());
        let ids = fs::read(&ids_path)
            .ok()
            .and_then(|read| documents(&read))
            .ok_or_else(changed)?;
        let mut canonical = Vec::new();
        for one in &ids {
            canonical.extend(crate::json::as_jq_writes(&jq::sorted(one)));
            canonical.push(b'\n');
        }
        let after = self.key.rsplit(':').next().unwrap_or_default();
        if self.hash(&canonical)? != after {
            return Err(changed());
        }
        let ids = ids.into_iter().next().unwrap_or_default();
        let (written, copy) = self.copy("pr-proposals.json");
        let mut list = Vec::new();
        for head in jq::each(get(&ids, &["heads"])).unwrap_or_default() {
            let (Some(url), Some(branch)) = (
                jq::tsv(get(head, &["url"])),
                jq::tsv(get(head, &["branch"])),
            ) else {
                break;
            };
            list.push((url, branch));
        }
        self.look(&list)?;

        let mut problems = String::new();
        for pr in &self.live {
            if get(pr, &["state"]) != "OPEN" {
                continue;
            }
            let url = get(pr, &["url"]);
            for known in jq::each(get(&ids, &["heads"])).unwrap_or_default() {
                if !same(get(known, &["url"]), url) {
                    continue;
                }
                let [number, branch, head, now] = [
                    get(pr, &["number"]),
                    get(pr, &["branch"]),
                    get(known, &["head"]),
                    get(pr, &["head"]),
                ]
                .map(|one| tsv(one).unwrap_or_default());
                if head != now {
                    let why = format!(
                        "#{number} got new commits during this errand, which only proposes. Look whose they are"
                    );
                    return Err(End::Person(why.into_bytes()));
                }
                if self.local(&branch) != head {
                    problems.push_str(&format!(
                        "\n- This errand only proposes. Put the branch {branch} back to {head}. If it is checked out: git reset --keep {head}"
                    ));
                }
            }
        }
        let got = crate::json::lossy(&copy).filter(is_list_of_threads);
        match &got {
            Some(got) => {
                let found = proposal_problems(got, &ids)
                    .ok_or_else(|| End::Broken("pr-comments.json has no threads".into()))?;
                problems.push_str(&as_list(&found));
            }
            None => problems.push_str(&format!(
                "\n- {} has to be a JSON object with an array \"threads\" of objects.",
                written.display()
            )),
        }
        if !problems.is_empty() {
            return Ok(Some(format!("The proposals are not complete:{problems}")));
        }
        let got = got.unwrap_or_default();

        fs::create_dir_all(self.proposals.join("goals")).map_err(|_| End::Broken(String::new()))?;
        for entry in jq::each(get(&ids, &["threads"])).unwrap_or_default() {
            let (Some(id), Some(number)) = (tsv(get(entry, &["id"])), tsv(get(entry, &["pr"])))
            else {
                break;
            };
            let Ok(pr_number) = serde_json::from_str::<Value>(&number) else {
                continue;
            };
            let Some(pr) = self.open_pr(&pr_number).cloned() else {
                continue;
            };
            // A thread that is settled by now gets no card, and one with a new comment gets another proposal.
            let thread = open_thread(&pr, &id, |_| {
                let known = jq::each(get(&ids, &["threads"]))?;
                let known = known
                    .into_iter()
                    .find(|one| get(one, &["id"]) == id.as_str())?;
                jq::at(known, "version").cloned()
            });
            let thread = thread
                .ok_or_else(|| End::Broken("the threads do not fit pr-comments.json".into()))?;
            let Some(thread) = thread else {
                continue;
            };
            let name = self.name(&number, &id)?;
            let file_of = self.file_of(&name);
            // This check can run twice for the same errand, if it was killed or had to wait.
            let kept = state::document(&file_of);
            let is_mine = kept
                .as_ref()
                .is_some_and(|kept| get(kept, &["key"]) == self.key.as_str());
            if !is_mine {
                let mine = jq::each(get(&got, &["threads"])).unwrap_or_default();
                let mine = mine
                    .into_iter()
                    .find(|one| same(get(one, &["id"]), get(&thread, &["id"])))
                    .and_then(clean);
                self.write(&name, &pr, &thread, |old| {
                    let unused = unused(old)?;
                    propose(&mine?, &pr, &thread, &unused)
                })?;
            } else if kept
                .as_ref()
                .is_some_and(|kept| is_true(get(kept, &["asked"])))
            {
                continue;
            }
            self.asks(&name);
        }
        let goal = self.goal_file();
        let is_goal = state::document(&goal).is_some_and(|file| get(&file, &["rounds"]).is_array());
        if !is_goal {
            return Err(End::Broken(format!(
                "{} is not what github/comments writes",
                goal.display()
            )));
        }
        let key = json!(self.key);
        self.store(&goal, |file| {
            let rounds = file.get_mut("rounds")?.as_array_mut()?;
            if !rounds.iter().any(|round| same(round, &key)) {
                rounds.push(key);
            }
            Some(())
        })?;
        Ok(None)
    }

    // --- After an errand that carries out ---

    /// What the worker has to complete, if anything
    fn carried(&mut self) -> Result<Option<String>, End> {
        let ids_path = self.state.join("pr-decided.json");
        let read = fs::read(&ids_path).unwrap_or_default();
        let mut lines = Vec::new();
        let mut decided = Vec::new();
        'all: for one in serde_json::Deserializer::from_slice(&read).into_iter::<Value>() {
            let Ok(one) = one else { break };
            let Some(cards) = jq::at(&one, "cards").and_then(jq::each) else {
                break;
            };
            for card in cards {
                let (Some(name), Some(at)) = (jq::at(card, "name"), jq::at(card, "at")) else {
                    break 'all;
                };
                lines.extend(format!("{}@{}\n", text(name), text(at)).into_bytes());
                decided.push(card.clone());
            }
        }
        let after = self.key.strip_prefix("comments-do:").unwrap_or_default();
        if self.hash(&lines)? != after {
            return Err(End::Broken("pr-decided.json was changed".into()));
        }
        let all = documents(&read)
            .and_then(|all| all.into_iter().next())
            .unwrap_or_default();
        // What the person has decided is in the files that no worker gets. Here are the cards that nothing has come of yet.
        let mut cards = Vec::new();
        for card in &decided {
            let (Some(name), Some(at)) = (tsv(get(card, &["name"])), tsv(get(card, &["at"])))
            else {
                break;
            };
            let not_about = || {
                End::Broken(format!(
                    "pr-decided.json is not about the cards in {}",
                    self.proposals.display()
                ))
            };
            let at: Value = serde_json::from_str(&at).map_err(|_| not_about())?;
            let kept = state::document(&self.file_of(&name)).ok_or_else(not_about)?;
            proposal::choices::check(&kept, &kept["decided"])?;
            let key = json!(self.key);
            let card = (|| {
                let done = same(jq::at(&kept, "carried")?, &key)
                    || same(jq::at(&kept, "key")?, &key)
                    || is_true(jq::path(&kept, &["done", "how"])?)
                    || jq::compare(jq::path(&kept, &["decided", "at"])?, &at).is_gt();
                if done {
                    return Some(None);
                }
                let decided_at = jq::path(&kept, &["decided", "at"])?;
                if !same(decided_at, &at) {
                    return None;
                }
                let card = json!({"name": jq::at(&kept, "name")?, "id": jq::path(&kept, &["thread", "id"])?,
                    "pr": jq::path(&kept, &["pr", "number"])?, "action": jq::path(&kept, &["decided", "action"])?,
                    "heads": jq::at(&kept, "heads")?});
                Some(Some(card))
            })();
            if let Some(card) = card.ok_or_else(not_about)? {
                cards.push(card);
            }
        }
        let (written, copy) = self.copy("pr-done.json");
        let mut prs =
            crate::json::lossy(&fs::read(self.state.join("prs.json")).unwrap_or_default())
                .unwrap_or_default();
        state::only_named(self.world, &mut prs);
        let mut list = Vec::new();
        for pr in jq::each(&prs).unwrap_or_default() {
            if get(pr, &["state"]) == "MERGED" {
                continue;
            }
            let (Some(url), Some(branch)) = (tsv(get(pr, &["url"])), tsv(get(pr, &["branch"])))
            else {
                break;
            };
            list.push((url, branch));
        }
        self.look(&list)?;

        let got = crate::json::lossy(&copy)
            .filter(is_list_of_threads)
            .unwrap_or_default();
        let mut made = Vec::new();
        if !cards.is_empty() {
            let mut problems = String::new();
            for pr in &self.live {
                if get(pr, &["state"]) != "OPEN" {
                    continue;
                }
                let [number, branch, head] = [
                    get(pr, &["number"]),
                    get(pr, &["branch"]),
                    get(pr, &["head"]),
                ]
                .map(|one| tsv(one).unwrap_or_default());
                if self.local(&branch) != head {
                    problems.push_str(&format!(
                        "\n- The branch {branch} here and #{number} are at different commits. Fetch, bring yours up to date, and push it, without force."
                    ));
                }
            }
            if got.is_null() {
                problems.push_str(&format!(
                    "\n- {} has to be a JSON object with an array \"threads\" of objects.",
                    written.display()
                ));
            } else {
                let found = done_problems(&got, &cards, &all)
                    .ok_or_else(|| End::Broken("pr-decided.json has no cards".into()))?;
                problems.push_str(&as_list(&found));
                // A commit has to be on a pull request that is open, and new since the proposal. The one of the thread goes first.
                for entry in jq::each(get(&got, &["threads"])).unwrap_or_default() {
                    let Some(Value::String(commit)) = jq::at(entry, "commit") else {
                        continue;
                    };
                    let is_hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
                    let bare = jq::before_the_end(commit);
                    if bare.is_empty() || !bare.chars().all(is_hex) {
                        continue;
                    }
                    let commit = tsv(&json!(commit)).unwrap_or_default();
                    let id = get(entry, &["id"]);
                    for card in cards.iter().filter(|card| same(get(card, &["id"]), id)) {
                        let heads = match get(card, &["heads"]) {
                            Value::Null | Value::Bool(false) => vec![],
                            heads => jq::each(heads)
                                .unwrap_or_default()
                                .into_iter()
                                .map(text_or_nothing)
                                .collect(),
                        };
                        let heads = heads.join(" ");
                        let (id, number) = (
                            tsv(get(card, &["id"])).unwrap_or_default(),
                            tsv(get(card, &["pr"])).unwrap_or_default(),
                        );
                        let mut open: Vec<&Value> = self
                            .live
                            .iter()
                            .filter(|pr| get(pr, &["state"]) == "OPEN")
                            .collect();
                        let number_of = serde_json::from_str::<Value>(&number).unwrap_or_default();
                        open.sort_by_key(|pr| !same(get(pr, &["number"]), &number_of));
                        let found = open.into_iter().find(|pr| {
                            let head = tsv(get(pr, &["head"])).unwrap_or_default();
                            self.is_ancestor(&commit, &head)
                        });
                        let Some(found) = found else {
                            problems.push_str(&format!(
                                "\n- {id}: its commit is on no open pull request of this goal."
                            ));
                            continue;
                        };
                        let other = tsv(get(found, &["number"])).unwrap_or_default();
                        if heads
                            .split_whitespace()
                            .any(|head| self.is_ancestor(&commit, head))
                        {
                            problems.push_str(&format!(
                                "\n- {id}: its commit was there before the proposal. Name the one with the change."
                            ));
                        }
                        let other: Value = serde_json::from_str(&other).unwrap_or_default();
                        let made_in = match same(&other, &number_of) {
                            true => Value::Null,
                            false => other,
                        };
                        made.push(json!({"id": id, "commit": commit, "in": made_in}));
                    }
                }
            }
            if !problems.is_empty() {
                return Ok(Some(format!(
                    "Not everything that was decided is done:{problems}"
                )));
            }
        }

        // The errand has done its work. Its key is used up, so from here on nothing that GitHub says may make it fail. What has
        // come of it is written down first. What cannot be done now, github/comments does at its next look, without a worker.
        for card in &cards {
            let [name, id, number] =
                ["name", "id", "pr"].map(|key| tsv(get(card, &[key])).unwrap_or_default());
            let kept = self.file_of(&name);
            self.store(&kept, |file| {
                let thread = jq::path(file, &["thread", "id"])?.clone();
                let mine = made.iter().find(|one| same(&one["id"], &thread));
                if let Some(mine) = mine {
                    let file = file.as_object_mut()?;
                    file.insert("made".into(), mine["commit"].clone());
                    file.insert("made_in".into(), mine["in"].clone());
                }
                Some(())
            })?;
            let program = self.world.program()?;
            let state = card::card(&program, &[OsStr::new("--state"), OsStr::new(&name)], b"");
            let state = match state {
                Ok(said) => crate::json::lossy(&said)
                    .map(|said| jq::raw(get(&said, &["state"])))
                    .unwrap_or_default(),
                Err(why) => {
                    crate::answer::tell(&why);
                    String::new()
                }
            };
            if state == "answered" {
                // The person has written something new, such as "stop". That goes before what the worker says now.
                // If it was taken back just now, the old decision holds.
                let at = state::document(&kept)
                    .map(|file| get(&file, &["decided", "at"]).clone())
                    .unwrap_or_default();
                match proposal::step(self.world, &name, Step::Take) {
                    Err(End::Broken(why)) => crate::answer::tell(&why),
                    Err(End::Unanswered(why)) => {
                        use std::io::Write;
                        let _ = std::io::stderr().write_all(why.as_bytes());
                    }
                    _ => {}
                }
                let holds = state::document(&kept).is_some_and(|file| {
                    let how = jq::path(&file, &["done", "how"]);
                    same(get(&file, &["decided", "at"]), &at) && how.is_some_and(Value::is_null)
                });
                if !holds {
                    continue;
                }
            }
            let number: Value = serde_json::from_str(&number).unwrap_or(Value::String(number));
            let pr = self.open_pr(&number).cloned();
            // With a newer comment, there will be another proposal, and this reply would not fit.
            let thread = match &pr {
                None => None,
                Some(pr) => {
                    let found = open_thread(pr, &id, |_| {
                        state::document(&kept).and_then(|kept| jq::at(&kept, "version").cloned())
                    });
                    found.ok_or_else(|| End::Broken(format!("cannot read {}", kept.display())))?
                }
            };
            let entry = jq::each(get(&got, &["threads"])).unwrap_or_default();
            let entry = entry
                .into_iter()
                .find(|one| get(one, &["id"]) == id.as_str())
                .cloned()
                .unwrap_or_default();
            let mut kind = if is_true(get(&entry, &["again"])) {
                "again"
            } else if !matches!(get(&entry, &["reply"]), Value::Null | Value::Bool(false))
                && get(&entry, &["reply"]) != ""
            {
                "reply"
            } else {
                "done"
            };
            let action = state::document(&kept)
                .map(|file| jq::raw(get(&file, &["decided", "action"])))
                .unwrap_or_default();
            if action != "text" && kind != "again" {
                kind = "done";
            }
            let (Some(pr), Some(thread), false) = (pr, thread, kind == "done") else {
                let key = json!(self.key);
                self.store(&kept, |file| {
                    file.as_object_mut()?.insert("carried".into(), key);
                    Some(())
                })?;
                continue;
            };
            self.write(&name, &pr, &thread, |old| {
                match is_true(get(&entry, &["again"])) {
                    true => {
                        let again = clean(get(&entry, &["again"]))?;
                        propose(
                            &again,
                            &pr,
                            &thread,
                            &["This is another proposal, after your last answer.".into()],
                        )
                    }
                    false => confirm(
                        get(&entry, &["reply"]),
                        jq::at(old, "made")?,
                        jq::at(old, "made_in")?,
                        &pr,
                        &thread,
                        old,
                    ),
                }
            })?;
        }

        for card in &decided {
            if !self.has_time() {
                break;
            }
            let Some(name) = tsv(get(card, &["name"])) else {
                break;
            };
            let Some(kept) = state::document(&self.file_of(&name)) else {
                continue;
            };
            let key = json!(self.key);
            if same(get(&kept, &["key"]), &key) && get(&kept, &["asked"]) == &json!(false) {
                self.asks(&name);
            } else if same(get(&kept, &["carried"]), &key)
                && jq::path(&kept, &["done", "how"]).is_some_and(Value::is_null)
                && let Some(pr) = self.open_pr(get(&kept, &["pr", "number"])).cloned()
            {
                let settled = proposal::step(self.world, &name, Step::Settle(Some(pr)));
                self.heard(settled);
            }
        }
        Ok(None)
    }
}

/// The documents in a file one behind the other, as jq reads them. `None` if one of them is broken.
fn documents(text: &[u8]) -> Option<Vec<Value>> {
    let text = String::from_utf8_lossy(text);
    let all = serde_json::Deserializer::from_str(&text).into_iter::<Value>();
    all.collect::<Result<Vec<_>, _>>().ok()
}

/// Is it an object with a list `threads` of objects, as the worker has to write it?
fn is_list_of_threads(value: &Value) -> bool {
    match jq::at(value, "threads") {
        Some(Value::Array(threads)) => threads.iter().all(Value::is_object),
        _ => false,
    }
}

/// A value in a text, but nothing for nothing, as `join` of jq has it
fn text_or_nothing(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        other => text(other),
    }
}

/// Problems, one in each line behind a dash
fn as_list(found: &[String]) -> String {
    let all = found.join("\n");
    all.lines().map(|line| format!("\n- {line}")).collect()
}

/// The thread with this ID on the pull request, if it is open and has no comment that the version leaves out. `None` if
/// something does not fit, `Some(None)` if there is no such thread.
fn open_thread(
    pr: &Value,
    id: &str,
    version: impl Fn(&Value) -> Option<Value>,
) -> Option<Option<Value>> {
    for thread in jq::each(jq::at(pr, "threads")?)? {
        if get(thread, &["id"]) != id || !is_true(jq::at(thread, "open")?) {
            continue;
        }
        let known = version(thread)?;
        if jq::without(jq::at(thread, "version")?, &known)?.is_empty() {
            return Some(Some(thread.clone()));
        }
    }
    Some(None)
}

// --- What is wrong with a proposal of a worker, one line each. Its texts are not repeated: the worker knows them. ---

fn wrong(value: &Value, most: usize) -> Option<String> {
    let Value::String(said) = value else {
        return Some("has to be a text".into());
    };
    if said.chars().all(jq::is_blank) {
        return Some("is blank".into());
    }
    let length = jq::length(said);
    if length > most {
        return Some(format!("has {length} characters, and {most} are the most"));
    }
    if said.contains("<!-- pefleet:") {
        return Some("has a marker of pefleet".into());
    }
    if said
        .chars()
        .any(|c| c != '\n' && c != '\t' && jq::is_control(c))
    {
        return Some("has control characters".into());
    }
    None
}

fn wrong_reply(value: &Value) -> Vec<String> {
    let mut wrong: Vec<String> = wrong(value, 500).into_iter().collect();
    if let Value::String(said) = value {
        if !said.is_empty() && said.matches('\n').count() + 1 > 20 {
            wrong.push("has more than 20 lines".into());
        }
        if said.chars().any(jq::is_unseen) {
            wrong.push("has characters that nobody can see".into());
        }
    }
    wrong
}

/// What is wrong with a proposal, each with the field
fn problems(p: &Value) -> Vec<String> {
    if !p.is_object() {
        return vec!["a proposal has to be an object".into()];
    }
    let mut found = Vec::new();
    let what = get(p, &["do"]);
    if !["change", "answer", "leave"].iter().any(|one| what == *one) {
        found.push("\"do\" has to be change, answer or leave".into());
    }
    found.extend(wrong(get(p, &["why"]), 300).map(|why| format!("\"why\" {why}")));
    found.extend(wrong(get(p, &["unsure"]), 250).map(|why| format!("\"unsure\" {why}")));
    if !(get(p, &["change"]).is_null() && what != "change") {
        found.extend(wrong(get(p, &["change"]), 400).map(|why| format!("\"change\" {why}")));
    }
    let replies = get(p, &["replies"]);
    if replies.is_null() && what == "leave" {
        return found;
    }
    if !replies.is_object() {
        found.push("\"replies\" has to be an object".into());
        return found;
    }
    for one in ["change", "answer"] {
        let reply = get(replies, &[one]);
        if reply.is_null() && what != one {
            continue;
        }
        found.extend(
            wrong_reply(reply)
                .into_iter()
                .map(|why| format!("\"replies\".\"{one}\" {why}")),
        );
    }
    found
}

/// The proposal with only what counts. `None` if it has no such form.
fn clean(p: &Value) -> Option<Value> {
    let replies = jq::at(p, "replies")?;
    let reply = |one: &str| jq::at(replies, one).cloned();
    Some(
        json!({"do": jq::at(p, "do")?, "why": jq::at(p, "why")?, "change": jq::at(p, "change")?, "unsure": jq::at(p, "unsure")?,
        "replies": {"change": reply("change")?, "answer": reply("answer")?}}),
    )
}

/// What is wrong with the proposals for the threads in pr-comments.json. `None` if that has no threads.
fn proposal_problems(got: &Value, ids: &Value) -> Option<Vec<String>> {
    let got = jq::each(get(got, &["threads"]))?;
    let mut known = Vec::new();
    for thread in jq::each(jq::at(ids, "threads")?)? {
        known.push(jq::at(thread, "id")?.clone());
    }
    let mut found = Vec::new();
    for id in &known {
        let mine: Vec<&&Value> = got
            .iter()
            .filter(|one| same(get(one, &["id"]), id))
            .collect();
        let id = text(id);
        match mine[..] {
            [one] => found.extend(problems(one).into_iter().map(|why| format!("{id}: {why}."))),
            _ => found.push(format!(
                "{id}: there has to be one entry for it, and there are {}.",
                mine.len()
            )),
        }
    }
    let unknown = got
        .iter()
        .filter(|one| !jq::is_in(get(one, &["id"]), &known.iter().collect::<Vec<_>>()))
        .count();
    if unknown > 0 {
        found.push(format!(
            "Entries whose id is not in pr-comments.md: {unknown}."
        ));
    }
    Some(found)
}

/// What is wrong with what the worker has done about the cards. `None` if pr-decided.json has no cards.
fn done_problems(got: &Value, cards: &[Value], all: &Value) -> Option<Vec<String>> {
    let got = jq::each(get(got, &["threads"]))?;
    let mut known = Vec::new();
    for card in jq::each(jq::at(all, "cards")?)? {
        known.push(jq::at(card, "id")?.clone());
    }
    let is_commit = |commit: &str| {
        let bare = jq::before_the_end(commit);
        (bare.len() == 40 || bare.len() == 64)
            && bare
                .chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    };
    let mut found = Vec::new();
    for card in cards {
        let id = get(card, &["id"]);
        let mine: Vec<&&Value> = got
            .iter()
            .filter(|one| same(get(one, &["id"]), id))
            .collect();
        let shown = text(id);
        let [one] = mine[..] else {
            found.push(format!(
                "{shown}: there has to be one entry for it, and there are {}.",
                mine.len()
            ));
            continue;
        };
        let action = get(card, &["action"]);
        let (commit, again, nothing) = (
            get(one, &["commit"]),
            get(one, &["again"]),
            get(one, &["nothing"]),
        );
        let n = usize::from(!commit.is_null())
            + usize::from(!again.is_null())
            + usize::from(nothing == &json!(true));
        let mut wrong = Vec::new();
        if n != 1 {
            wrong.push("it needs exactly one of \"commit\", \"nothing\" and \"again\"".to_string());
        }
        if !commit.is_null() && !commit.as_str().is_some_and(is_commit) {
            wrong.push("\"commit\" has to be the full ID of a commit".into());
        }
        if nothing == &json!(true) && action != "text" {
            wrong.push("\"nothing\" is only for \"text\". Make the change, or propose something else with \"again\"".into());
        }
        if !commit.is_null() && action == "again" {
            wrong.push("the person wants another proposal and no commit. Use \"again\"".into());
        }
        if !again.is_null() {
            wrong.extend(
                problems(again)
                    .into_iter()
                    .map(|why| format!("in \"again\", {why}")),
            );
        } else if action == "text" && get(one, &["reply"]) != "" {
            wrong.extend(
                wrong_reply(get(one, &["reply"]))
                    .into_iter()
                    .map(|why| format!("\"reply\" {why}. It can be \"\"")),
            );
        }
        found.extend(wrong.into_iter().map(|why| format!("{shown}: {why}.")));
    }
    let unknown = got
        .iter()
        .filter(|one| !jq::is_in(get(one, &["id"]), &known.iter().collect::<Vec<_>>()))
        .count();
    if unknown > 0 {
        found.push(format!(
            "Entries whose id is not in pr-decided.json: {unknown}."
        ));
    }
    Some(found)
}

// --- From a proposal to the file about it with the card ---

/// Runs of control characters and blanks become one blank.
fn one_line(said: &str) -> String {
    let mut line = String::with_capacity(said.len());
    let mut in_run = false;
    for c in said.chars() {
        let is_space = jq::is_control(c) || jq::is_blank(c);
        if is_space && !in_run {
            line.push(' ');
        } else if !is_space {
            line.push(c);
        }
        in_run = is_space;
    }
    line
}

/// `line` of the scripts, for a value that has to be a text
fn line_of(value: &Value) -> Option<String> {
    value.as_str().map(one_line)
}

fn quoted(said: &str) -> String {
    let said = said.replace('\r', "");
    let lines: Vec<String> = said.split('\n').map(|line| format!("> {line}")).collect();
    lines.join("\n")
}

fn names(all: &[String]) -> String {
    match all {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The comments in the card. The newest comment stays, and the oldest go first.
fn told(comments: &Value, most: i64) -> Option<String> {
    let mut all = Vec::new();
    for comment in jq::each(comments)? {
        let answered = match is_true(jq::at(comment, "is_answer")?) {
            true => " (answered by pefleet)",
            false => "",
        };
        let said = jq::at(comment, "text")?.as_str()?.replace('\r', "");
        let said: String = said
            .chars()
            .filter(|&c| c == '\n' || c == '\t' || !jq::is_control(c))
            .collect();
        all.push(format!(
            "{}{answered}:\n{said}",
            text(jq::at(comment, "login")?)
        ));
    }
    let (mut out, mut left, mut full) = (Vec::new(), most - 60, false);
    for one in all.iter().rev() {
        let length = jq::length(one) as i64;
        if length + 2 <= left {
            out.insert(0, one.clone());
            left -= length + 2;
        } else {
            if out.is_empty() {
                out = vec![jq::first(one, usize::try_from(left.max(0)).unwrap_or(0))];
            }
            full = true;
            break;
        }
    }
    let shortened = match full {
        true => "(shortened, see the address)\n\n",
        false => "",
    };
    Some(format!("{shortened}{}", out.join("\n\n")))
}

fn place(thread: &Value) -> Option<String> {
    let path = jq::at(thread, "path")?;
    let place = match is_true(path) {
        true => {
            let line = jq::at(thread, "line")?;
            let line = match is_true(line) {
                true => format!(", line {}", text(line)),
                false => String::new(),
            };
            format!(" ({}{line})", jq::first(&line_of(path)?, 150))
        }
        false => String::new(),
    };
    Some(format!("{}{place}", text(jq::at(thread, "url")?)))
}

/// Put as much of the comments into the card as it can hold.
fn with_about(
    mut card: Map<String, Value>,
    thread: &Value,
    said: &[String],
) -> Option<Map<String, Value>> {
    let said: String = said.iter().map(|one| format!("{one}\n\n")).collect();
    let left_out = jq::at(thread, "left_out")?;
    let left_out = match jq::compare(left_out, &json!(0)).is_gt() {
        true => format!(
            "\nComments of others that are not shown: {}",
            text(left_out)
        ),
        false => String::new(),
    };
    let head = format!("{said}{}{left_out}\n\n", place(thread)?);
    let mut used = jq::length(&head) as i64;
    for key in ["title", "decide", "recommend", "unsure"] {
        used += jq::length_of(card.get(key).unwrap_or(&Value::Null))?;
    }
    for option in jq::each(card.get("options").unwrap_or(&Value::Null))? {
        used += jq::length_of(option)?;
    }
    let room = (CARD - used).min(1200);
    let told = told(jq::at(thread, "comments")?, room)?;
    card.insert("about".into(), json!(format!("{head}{told}")));
    Some(card)
}

fn for_whom(thread: &Value) -> Option<String> {
    let mut last = &Value::Null;
    for comment in jq::each(jq::at(thread, "comments")?)? {
        if is_true(jq::at(comment, "counts")?) {
            last = comment;
        }
    }
    let login = match jq::at(last, "login")? {
        Value::Null | Value::Bool(false) => &json!("somebody"),
        login => login,
    };
    Some(jq::first(&line_of(login)?, 45))
}

/// A commit that was pushed for a decision whose reply nobody has got
fn pushed(old: &Value) -> Option<Value> {
    if old.is_null() {
        return Some(Value::Null);
    }
    let done = jq::at(old, "done")?;
    let how = jq::at(done, "how")?;
    let is_open = jq::at(done, "reply")?.is_null() && (how.is_null() || how == "differs");
    Some(match is_open {
        true => jq::at(old, "made")?.clone(),
        false => Value::Null,
    })
}

/// What the person is told about the card before this one
fn unused(old: &Value) -> Option<Vec<String>> {
    if old.is_null()
        || jq::at(old, "decided")?.is_null()
        || !jq::path(old, &["done", "how"])?.is_null()
        || !jq::path(old, &["done", "reply"])?.is_null()
    {
        return Some(vec![]);
    }
    let made = jq::at(old, "made")?;
    Some(vec![match is_true(made) {
        true => UNUSED_CHANGE.replace("HEAD", &first_of(made)?),
        false => UNUSED.into(),
    }])
}

/// `.[:8]` of a value: of a text its first characters, of nothing nothing
fn first_of(value: &Value) -> Option<String> {
    match value {
        Value::String(said) => Some(jq::first(said, 8)),
        Value::Null => Some("null".into()),
        _ => None,
    }
}

fn file(
    pr: &Value,
    thread: &Value,
    old: &Value,
    key: &str,
    goal: &str,
    name: &str,
    heads: Value,
) -> Option<Map<String, Value>> {
    let mut people: Vec<Value> = Vec::new();
    for comment in jq::each(jq::at(thread, "comments")?)? {
        if is_true(jq::at(comment, "counts")?) {
            people
                .push(json!({"id": jq::at(comment, "node")?, "login": jq::at(comment, "login")?}));
        }
    }
    people.sort_by(|one, other| jq::compare(&one["id"], &other["id"]));
    people.dedup_by(|later, earlier| same(&later["id"], &earlier["id"]));
    let pushed = pushed(old)?;
    let made_in = match is_true(&pushed) {
        true => jq::at(old, "made_in")?.clone(),
        false => Value::Null,
    };
    let before = match old {
        Value::Null => vec![],
        old => {
            let mut before = match jq::at(old, "before")? {
                Value::Null => vec![],
                Value::Array(before) => before.clone(),
                _ => return None,
            };
            let mut without = old.as_object()?.clone();
            without.shift_remove("before");
            before.push(Value::Object(without));
            before
        }
    };
    let file = json!({"name": name, "goal": goal, "pr": jq::pick(pr, &["url", "number", "id"])?,
        "thread": jq::pick(thread, &["id", "kind", "url", "path", "line"])?, "people": people,
        "version": jq::at(thread, "version")?, "commit": jq::at(pr, "head")?, "heads": heads, "key": key,
        "at": proposal::now(), "asked": false, "carried": null, "made": pushed, "made_in": made_in, "decided": null, "done": null,
        "before": before});
    match file {
        Value::Object(file) => Some(file),
        _ => None,
    }
}

fn ordered_actions(what: &str, available: impl Fn(&str) -> bool) -> Option<Vec<&'static str>> {
    let order = match what {
        "change" => ["change", "answer", "leave"],
        "answer" => ["answer", "change", "leave"],
        "leave" => ["leave", "answer", "change"],
        _ => return None,
    };
    let mut actions: Vec<&str> = order.into_iter().filter(|one| available(one)).collect();
    if actions.len() == 1 {
        actions.push("again");
    }
    Some(actions)
}

pub(super) fn change_option(file: &Value) -> Option<usize> {
    let p = &file["proposal"];
    if !problems(p).is_empty() || !p["change"].is_string() || !p["replies"]["change"].is_string() {
        return None;
    }
    let actions = ordered_actions(p["do"].as_str()?, |one| {
        one == "leave" || p["replies"][one].is_string()
    })?;
    if file["actions"] != json!(actions)
        || file["card"]["options"].as_array()?.len() != actions.len()
    {
        return None;
    }
    actions.iter().position(|a| *a == "change").map(|i| i + 1)
}

fn propose(p: &Value, pr: &Value, thread: &Value, said: &[String]) -> Option<Map<String, Value>> {
    let who = for_whom(thread)?;
    let mut again = Vec::new();
    for reviewer in jq::each(jq::at(pr, "reviewers")?)? {
        let id = jq::at(reviewer, "id")?;
        if is_true(jq::at(reviewer, "is_bot")?)
            || same(id, jq::at(pr, "author")?)
            || same(id, jq::at(pr, "me")?)
        {
            continue;
        }
        let mut has_written = false;
        for comment in jq::each(jq::at(thread, "comments")?)? {
            if is_true(jq::at(comment, "counts")?) && same(jq::at(comment, "node")?, id) {
                has_written = true;
                break;
            }
        }
        if has_written {
            again.push(line_of(jq::at(reviewer, "login")?)?);
        }
    }
    let again = match names(&again) {
        many if jq::length(&many) > 40 => "them".to_string(),
        again => again,
    };
    let asks = match again.is_empty() {
        true => String::new(),
        false => format!(", ask {again} again"),
    };
    let what = get(p, &["do"]).as_str()?;
    let reply = |one: &str| get(p, &["replies", one]);
    let mut all = Map::new();
    if is_true(get(p, &["change"])) && is_true(reply("change")) {
        let option = match what {
            "change" => "Change it, post the reply",
            _ => "Change it, post the other reply",
        };
        let also = match again.is_empty() {
            true => String::new(),
            false => format!("\nIt asks {again} for another review too."),
        };
        let says = format!(
            "The worker makes the change and pushes it. Then pefleet posts this with your login, and adds the commit:\n{}{also}",
            quoted(reply("change").as_str()?)
        );
        all.insert(
            "change".into(),
            json!({"option": format!("{option}{asks}"), "says": says}),
        );
    }
    if is_true(reply("answer")) {
        let option = match what {
            "change" => "Change nothing, post the other reply",
            "answer" => "Post the reply, change nothing",
            _ => "Post the reply",
        };
        let says = format!(
            "Nothing is changed. pefleet posts this with your login:\n{}",
            quoted(reply("answer").as_str()?)
        );
        all.insert("answer".into(), json!({"option": option, "says": says}));
    }
    all.insert("leave".into(), json!({"option": "Leave it alone: no change, no reply", "says": "Nothing is changed, and nothing is posted."}));
    all.insert("again".into(), json!({"option": "Look at it again and propose something else", "says": "Nothing is posted. The worker proposes something else."}));
    let actions = ordered_actions(what, |one| all.contains_key(one))?;
    let decide: Vec<String> = actions
        .iter()
        .enumerate()
        .map(|(n, one)| format!("{}: {}", n + 1, text(&all[*one]["says"])))
        .collect();
    let decide = format!(
        "{}\n\nThe comments then get a 👀 from you, as the sign that they are dealt with.\n\nOr press a and write what to do instead. \"reply: ...\" posts your own words.",
        decide.join("\n\n")
    );
    let first = match what {
        "change" => "Change it.",
        "answer" => "Only answer.",
        _ => "Leave it alone.",
    };
    let change = match is_true(get(p, &["change"])) {
        true => format!("\n\nWhat would change: {}", text(get(p, &["change"]))),
        false => String::new(),
    };
    let recommend = format!(
        "{first} {}{change}\n\nProposed at {}.",
        text(get(p, &["why"])),
        first_of(jq::at(pr, "head")?)?
    );
    let options: Vec<Value> = actions
        .iter()
        .map(|one| all[*one]["option"].clone())
        .collect();
    let card = json!({"title": format!("Follow the proposal for {who} on #{}?", text(jq::at(pr, "number")?)), "decide": decide,
        "recommend": recommend, "unsure": get(p, &["unsure"]), "options": options, "yes": 1});
    let card = with_about(card.as_object()?.clone(), thread, said)?;
    let file =
        json!({"kind": "proposal", "proposal": p, "reply": null, "actions": actions, "card": card});
    file.as_object().cloned()
}

fn confirm(
    reply: &Value,
    made: &Value,
    made_in: &Value,
    pr: &Value,
    thread: &Value,
    old: &Value,
) -> Option<Map<String, Value>> {
    let is_made = is_true(made);
    let (adds, asks, recommend) = match is_made {
        true => {
            let made_in = match is_true(made_in) {
                true => format!(", in #{}", text(made_in)),
                false => String::new(),
            };
            (
                ", and adds the commit",
                " Who has reviewed this and has nothing open any more is asked for another review.",
                format!(
                    "The change is in {}{made_in}, and it is pushed.",
                    first_of(made)?
                ),
            )
        }
        false => ("", "", "Nothing was changed for it.".to_string()),
    };
    let decide = format!(
        "1: pefleet posts this with your login{adds}:\n{}\n\n2: Nothing is posted.\n\nThe comments then get a 👀 from you, as the sign that they are dealt with.{asks}\n\nOr press a and write what to do instead. \"reply: ...\" posts your own words.",
        quoted(reply.as_str()?)
    );
    let card = json!({"title": format!("Post this reply to {} on #{}?", for_whom(thread)?, text(jq::at(pr, "number")?)),
        "decide": decide, "recommend": format!("Post it. The worker has done what you wrote, and this says so. {recommend}"),
        "unsure": "Nobody but the worker has looked at this yet.", "options": ["Post it", "Post nothing"], "yes": 1});
    let card = with_about(card.as_object()?.clone(), thread, &[])?;
    let file = json!({"kind": "reply", "proposal": jq::at(old, "proposal")?, "reply": reply, "actions": ["post", "nothing"], "card": card});
    file.as_object().cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_proposal_is_checked_as_the_script_did() {
        let good = json!({"do": "leave", "why": "Fine.", "unsure": "Nothing."});
        assert!(problems(&good).is_empty());
        let bad = json!({"do": "change", "why": " \n", "unsure": "x".repeat(251), "change": 1,
            "replies": {"change": "a\u{200b}\n".repeat(21), "answer": null}});
        assert_eq!(
            problems(&bad),
            [
                "\"why\" is blank",
                "\"unsure\" has 251 characters, and 250 are the most",
                "\"change\" has to be a text",
                "\"replies\".\"change\" has more than 20 lines",
                "\"replies\".\"change\" has characters that nobody can see",
            ]
        );
        assert_eq!(
            problems(&json!({"do": "answer", "why": "a", "unsure": "b", "replies": "c"}))
                .last()
                .unwrap(),
            "\"replies\" has to be an object"
        );
        assert_eq!(
            wrong(&json!("a\u{1}"), 9),
            Some("has control characters".into())
        );
        assert_eq!(wrong(&json!("a\n\tb"), 9), None);
    }

    #[test]
    fn a_line_has_no_runs_of_blanks() {
        assert_eq!(one_line("a \t\u{7f}b\n"), "a b ");
        assert_eq!(names(&["a".into(), "b".into(), "c".into()]), "a, b and c");
        assert_eq!(quoted("a\r\nb"), "> a\n> b");
    }

    #[test]
    fn the_newest_comment_stays() {
        let comments = json!([{"login": "a", "is_answer": false, "text": "old"}, {"login": "b", "is_answer": true, "text": "new\u{1}"}]);
        assert_eq!(
            told(&comments, 1200).unwrap(),
            "a:\nold\n\nb (answered by pefleet):\nnew"
        );
        assert_eq!(
            told(&comments, 60 + 30).unwrap(),
            "(shortened, see the address)\n\nb (answered by pefleet):\nnew"
        );
        assert_eq!(
            told(&comments, 60 + 5).unwrap(),
            "(shortened, see the address)\n\nb (an"
        );
    }
}
