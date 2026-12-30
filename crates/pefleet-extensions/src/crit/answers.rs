//! A reply counts only while the exact conversation we read back remains open.
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const AUTHOR: &str = "pefleet worker";
const LIMIT: Duration = Duration::from_millis(400);

#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Revision {
    from: String,
    to: String,
    files: Vec<String>,
    default_range: bool,
}

fn git(args: &[&str]) -> Option<String> {
    Git::of(".")
        .answer_within(args, LIMIT)
        .map(|out| crate::git::line(&out))
}

impl Revision {
    fn current(&self, world: &World, paths: &[PathBuf]) -> bool {
        if !paths.is_empty() {
            return hashes(paths).as_ref() == Some(&self.files);
        }
        !self.default_range || default_range(world, &self.from, &self.to) == Some(true)
    }
    fn accepts(&self, answers: &state::ReviewAnswers) -> bool {
        if self.files.is_empty() {
            answers.from.as_ref() == Some(&self.from)
                && answers.to.as_ref() == Some(&self.to)
                && answers.files.is_none()
        } else {
            answers.from.is_none()
                && answers.to.is_none()
                && answers.files.as_ref() == Some(&self.files)
        }
    }
}

fn default_range(world: &World, from: &str, to: &str) -> Option<bool> {
    let (Ok(branch), Some(target)) = (world.branch(), world.target()) else {
        return Some(false);
    };
    let tip = format!("refs/heads/{branch}");
    let base = format!("refs/heads/{}", target.to_string_lossy());
    Some(git(&["rev-parse", "--verify", &tip])? == to && git(&["merge-base", &base, to])? == from)
}

fn hashes(paths: &[PathBuf]) -> Option<Vec<String>> {
    paths
        .iter()
        .map(|p| {
            use std::os::unix::fs::OpenOptionsExt;
            let mut file = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
                .open(p)
                .ok()?;
            if !file.metadata().ok()?.is_file() {
                return None;
            }
            let mut hash = Sha256::new();
            io::copy(&mut file, &mut hash).ok()?;
            Some(format!("{:x}", hash.finalize()))
        })
        .collect()
}

#[derive(Serialize, Deserialize, Default)]
struct Record {
    active: String,
    last: Option<Round>,
    // Reserved before invoking crit. A retry may confirm it but cannot send it again.
    deliveries: Vec<Delivery>,
    seed: Option<(String, Vec<Value>)>,
}

#[derive(Serialize, Deserialize)]
struct Round {
    id: String,
    session: String,
    revision: Revision,
    questions: BTreeMap<String, Value>,
}

#[derive(Serialize, Deserialize)]
struct Delivery {
    session: String,
    revision: Revision,
    before: Value,
    body: String,
    confirmed: Option<Value>,
    pending: bool,
}

impl Delivery {
    fn confirm(&mut self, roots: &[Value]) {
        if !self.pending {
            return;
        }
        self.pending = false;
        let Some(root) = unique(roots, |r| same_id(r, &self.before)) else {
            return;
        };
        let mut prior = root.clone();
        let Some(reply) = prior["replies"].as_array_mut().and_then(Vec::pop) else {
            return;
        };
        if prior == self.before
            && reply["author"] == AUTHOR
            && reply["body"] == self.body
            && reply["id"].as_str().is_some_and(|s| !s.is_empty())
            && prior["replies"]
                .as_array()
                .is_some_and(|rs| rs.iter().all(|r| r["id"] != reply["id"]))
        {
            self.confirmed = Some(root.clone());
        }
    }
}

fn same_id(a: &Value, b: &Value) -> bool {
    a["id"] == b["id"] && a["path"] == b["path"]
}

fn unique(all: &[Value], matches: impl Fn(&Value) -> bool) -> Option<&Value> {
    let mut found = all.iter().filter(|r| matches(r));
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

// The flat export can omit IDs. Require a unique match in both directions.
fn matches_export(root: &Value, flat: &Value) -> bool {
    for key in [
        "id",
        "path",
        "scope",
        "body",
        "author",
        "head_sha",
        "side",
        "quote",
        "start_line",
        "end_line",
    ] {
        if !flat[key].is_null() && flat[key] != root[key] {
            return false;
        }
    }
    if !flat["replies"].is_null() && !flat["replies"].is_array() {
        return false;
    }
    let replies = flat["replies"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    root["replies"].as_array().is_some_and(|stored| {
        stored.len() == replies.len()
            && stored.iter().zip(replies).all(|(a, b)| {
                a["body"] == b["body"]
                    && ["id", "author"]
                        .iter()
                        .all(|k| b[k].is_null() || a[k] == b[k])
            })
    })
}

fn corresponding<'a>(roots: &'a [Value], flat: &[Value], item: &Value) -> Option<&'a Value> {
    let root = unique(roots, |r| matches_export(r, item))?;
    unique(flat, |f| matches_export(root, f))?;
    unique(roots, |r| same_id(root, r))
}

/// Keep only conversation fields. Never transfer remote IDs or executable actions.
fn thread(raw: &Value, path: Option<&str>) -> Option<Value> {
    if !matches!(raw["resolved"], Value::Null | Value::Bool(false)) {
        return None;
    }
    let id = raw["id"].as_str()?;
    if !id.starts_with(if path.is_some() { "c_" } else { "r_" }) || raw["body"].as_str()?.is_empty()
    {
        return None;
    }
    let mut root = json!({"id":id,"body":raw["body"],"replies":[]});
    root["scope"] = json!(if path.is_none() {
        "review"
    } else if raw["start_line"].as_u64().unwrap_or(0) > 0 {
        "line"
    } else {
        "file"
    });
    if let Some(p) = path {
        root["path"] = json!(p)
    }
    for k in [
        "author",
        "start_line",
        "end_line",
        "side",
        "quote",
        "anchor",
        "head_sha",
        "drifted",
    ] {
        if let Some(v) = raw.get(k) {
            root[k] = v.clone()
        }
    }
    if !raw["replies"].is_null() {
        for r in raw["replies"].as_array()? {
            root["replies"]
                .as_array_mut()?
                .push(json!({"id":r["id"],"body":r["body"].as_str()?,"author":r["author"]}));
        }
    }
    Some(root)
}

pub struct Review {
    key: String,
    generation: String,
    revision: Revision,
    paths: Vec<PathBuf>,
    cwd: String,
    dir: PathBuf,
    expected: Option<String>,
    replies: Vec<(Value, String)>,
}

impl Review {
    pub fn begin(
        world: &World,
        config: &Value,
        from: &str,
        to: &str,
        files: &OsStr,
    ) -> Option<Self> {
        let cwd = fs::canonicalize(".").ok()?.to_str()?.to_owned();
        let paths = files
            .to_str()?
            .split_terminator('\n')
            .map(|p| {
                let path = fs::canonicalize(p).ok()?;
                (path.to_str()? == p).then_some(path)
            })
            .collect::<Option<Vec<_>>>()?;
        let default = files.is_empty() && default_range(world, from, to)?;
        let scope = json!([
            world.goal()?.to_str()?,
            world.step().unwrap_or_default().to_str()?,
            cwd,
            world.own_branch().unwrap_or_default().to_str()?,
            paths,
            (!default).then_some((from, to))
        ]);
        let key = format!("{:x}", Sha256::digest(scope.to_string()));
        let mut review = Self {
            key,
            generation: state::review_generation()?,
            revision: Revision {
                from: from.into(),
                to: to.into(),
                files: hashes(&paths)?,
                default_range: default,
            },
            paths,
            dir: reviews(world, config)?,
            cwd,
            expected: None,
            replies: vec![],
        };
        let lock = state::review_record(world, &review.key)?;
        let mut record = lock.read::<Record>().ok()?.unwrap_or_default();
        // Recover only a send interrupted before readback, before this review can add replies.
        if let Some(pending) = record
            .deliveries
            .iter()
            .find(|d| d.pending && d.revision == review.revision)
        {
            let session = pending.session.clone();
            let roots = review.roots(&session, &review.revision)?;
            for d in &mut record.deliveries {
                if d.session == session && d.revision == review.revision {
                    d.confirm(&roots)
                }
            }
        }
        record.active = review.generation.clone();
        lock.save(&record).ok()?;
        match state::review_answers(world) {
            Ok(input) => {
                if review.prepare(&record, input).is_none() {
                    tell("Skipped stale or unmatched crit answers.");
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => tell("Cannot read crit-answers.json. No answers sent."),
        }
        Some(review)
    }

    fn locked(&self, world: &World) -> Option<(state::Receipt, Record)> {
        let lock = state::review_record(world, &self.key)?;
        let record = lock.read::<Record>().ok()??;
        (record.active == self.generation).then_some((lock, record))
    }

    fn roots(&self, session: &str, revision: &Revision) -> Option<Vec<Value>> {
        if session.len() != 12 || !session.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let path = self.dir.join(session).join("review.json");
        use std::io::Read;
        use std::os::unix::fs::OpenOptionsExt;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(path)
            .ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() > 16_000_000 {
            return None;
        }
        let raw: Value = serde_json::from_reader(file.take(16_000_001)).ok()?;
        if raw["cwd"] != self.cwd
            || (self.paths.is_empty()
                && raw["cli_args"] != json!([format!("range:{}..{}", revision.from, revision.to)]))
        {
            return None;
        }
        let mut roots = vec![];
        if let Some(all) = raw["review_comments"].as_array() {
            roots.extend(all.iter().filter_map(|r| thread(r, None)));
        }
        if let Some(files) = raw["files"].as_object() {
            for (p, file) in files {
                if let Some(all) = file["comments"].as_array() {
                    roots.extend(all.iter().filter_map(|r| thread(r, Some(p))));
                }
            }
        }
        Some(roots)
    }

    fn prepare(&mut self, record: &Record, input: state::ReviewAnswers) -> Option<()> {
        let last = record.last.as_ref()?;
        if input.version != 1 || input.round != last.id || !self.revision.accepts(&input) {
            return None;
        }
        let old = &last.revision;
        let new = &self.revision;
        let moving = old != new;
        if moving
            && !(old.default_range
                && new.default_range
                && old.from == new.from
                && git(&["merge-base", "--is-ancestor", &old.to, &new.to]).is_some())
        {
            return None;
        }
        let roots = self.roots(&last.session, old)?;
        let session = if moving {
            range_key(&self.cwd, &format!("range:{}..{}", new.from, new.to))?
        } else {
            last.session.clone()
        };
        let diffs = if moving {
            changes(&old.from, &old.to).zip(changes(&new.from, &new.to))
        } else {
            None
        };
        for a in &input.answers {
            if a.body.trim().is_empty()
                || input.answers.iter().filter(|x| x.key == a.key).count() != 1
            {
                tell("Skipped an empty or duplicate crit answer.");
                continue;
            }
            let Some(root) = last
                .questions
                .get(&a.key)
                .filter(|q| unique(&roots, |r| same_id(q, r)) == Some(*q))
            else {
                tell("Skipped a missing or changed crit question.");
                continue;
            };
            let mut question = root.clone();
            if moving {
                let unchanged = root["path"].as_str().is_some_and(|p| {
                    diffs.as_ref().is_some_and(|(before, now)| {
                        before
                            .get(p.as_bytes())
                            .is_some_and(|b| Some(b) == now.get(p.as_bytes()))
                    })
                });
                let mut prompt = root.clone();
                prompt["replies"] = json!([]);
                let original = super::line(&prompt, &old.to)?;
                if root["scope"] != "review"
                    && (!unchanged
                        || root["drifted"] == true
                        || !(root["head_sha"].is_null() || root["head_sha"] == old.to))
                {
                    question = json!({"id":format!("r_{}_{}",last.id,a.key),"scope":"review","replies":root["replies"]});
                    if let Some(author) = root.get("author") {
                        question["author"] = author.clone()
                    }
                }
                question.as_object_mut()?.remove("head_sha");
                question["body"] = json!(format!(
                    "Previous review {}..{}{}\n{}",
                    old.from,
                    old.to,
                    root["side"]
                        .as_str()
                        .map(|s| format!(" ({s})"))
                        .unwrap_or_default(),
                    original
                ));
            }
            self.replies.push((question, a.body.clone()));
        }
        self.expected = Some(session);
        Some(())
    }

    pub fn seed(&mut self, world: &World, review: &mut Value) -> Option<()> {
        let session = self.expected.as_ref()?;
        let (lock, mut record) = self.locked(world)?;
        let last = record.last.as_ref()?;
        if self.revision == last.revision {
            return Some(());
        }
        if last.session == *session || !self.revision.current(world, &self.paths) {
            return None;
        }
        let roots = self
            .replies
            .iter()
            .map(|(q, _)| q.clone())
            .collect::<Vec<_>>();
        let dir = self.dir.join(session);
        if dir.exists() {
            if record.seed.as_ref() != Some(&(session.clone(), roots)) {
                return None;
            }
            return Some(());
        }
        let mut seeded = review.clone();
        let mut general = vec![];
        for mut root in roots.clone() {
            if let Some(p) = root["path"].as_str().map(str::to_owned) {
                root.as_object_mut()?.remove("path");
                root.as_object_mut()?.remove("scope");
                let comments = &mut seeded["files"][p]["comments"];
                if comments.is_null() {
                    *comments = json!([])
                }
                comments.as_array_mut()?.push(root);
            } else {
                general.push(root)
            }
        }
        seeded["review_comments"] = json!(general);
        super::seed(&dir, &seeded).ok()?;
        record.seed = Some((session.clone(), roots));
        lock.save(&record).ok()?;
        *review = seeded;
        Some(())
    }

    pub fn wants_answers(&self) -> bool {
        !self.replies.is_empty()
    }

    pub fn skip(&mut self) {
        self.replies.clear();
        tell("Could not verify the review for these answers. Check the questions in crit.");
    }

    pub fn send(&mut self, world: &World, session: &str, stopped: &AtomicBool) -> Option<()> {
        let replies = std::mem::take(&mut self.replies);
        if Some(session) != self.expected.as_deref() || !self.revision.current(world, &self.paths) {
            return None;
        }
        let (lock, mut record) = self.locked(world)?;
        let flat = open_comments(session)?;
        let roots = self.roots(session, &self.revision)?;
        let mut matched = vec![];
        for f in &flat {
            if stopped.load(Ordering::Relaxed) {
                return None;
            }
            if let Some(root) = corresponding(&roots, &flat, f) {
                matched.push(root);
            }
        }
        let mut batch = vec![];
        for (before, body) in replies {
            if record
                .deliveries
                .iter()
                .any(|d| d.session == session && d.revision == self.revision && d.before == before)
            {
                continue;
            }
            if !matched.contains(&&before) {
                tell("A question changed before its answer could be sent.");
                continue;
            }
            let mut entry = json!({"reply_to":before["id"],"body":body});
            if let Some(p) = before.get("path") {
                entry["file"] = p.clone()
            }
            batch.push(entry);
            record.deliveries.push(Delivery {
                session: session.into(),
                revision: self.revision.clone(),
                before,
                body,
                confirmed: None,
                pending: true,
            });
        }
        lock.save(&record).ok()?;
        if batch.is_empty() {
            return Some(());
        }
        if stopped.load(Ordering::Relaxed) {
            return None;
        }
        let args = [
            "comment",
            "--session",
            session,
            "--json",
            "--author",
            AUTHOR,
        ];
        let result = run::request_within(
            OsStr::new(CRIT),
            &args,
            serde_json::to_vec(&batch).ok()?,
            Duration::from_millis(800),
        );
        if !result.is_ok_and(|r| r.succeeded() && r.has_read_all) {
            tell("crit did not acknowledge the answers. Checking the actual replies.");
        }
        let roots = self.roots(session, &self.revision)?;
        for d in record.deliveries.iter_mut().rev().take(batch.len()) {
            d.confirm(&roots);
        }
        lock.save(&record).ok()?;
        record
            .deliveries
            .iter()
            .rev()
            .take(batch.len())
            .all(|d| d.confirmed.is_some())
            .then_some(())
    }

    pub fn finish(&self, world: &World, session: &str, flat: &[Value]) -> Option<String> {
        let (lock, mut record) = self.locked(world)?;
        let roots = self.roots(session, &self.revision);
        let usable =
            roots.is_some() && !flat.is_empty() && self.revision.current(world, &self.paths);
        if !usable
            && !flat.is_empty()
            && record
                .deliveries
                .iter()
                .any(|d| d.revision == self.revision)
        {
            return None;
        }
        let roots = roots.unwrap_or_default();
        let mut questions = BTreeMap::new();
        let mut lines = vec![];
        let mut kept = vec![];
        for (i, item) in flat.iter().enumerate() {
            let mut text = super::line(item, &self.revision.to)?;
            if usable && let Some(root) = corresponding(&roots, flat, item) {
                if let Some(d) = record.deliveries.iter().position(|d| {
                    d.session == session
                        && d.revision == self.revision
                        && d.confirmed.as_ref() == Some(root)
                }) {
                    kept.push(record.deliveries.swap_remove(d));
                    continue;
                }
                let key = (i + 1).to_string();
                text += &format!("\n  crit key {key}");
                questions.insert(key, root.clone());
            }
            lines.push(text);
        }
        record.deliveries = kept;
        record.seed = None;
        record.last = None;
        if !questions.is_empty() {
            let mut example = json!({"version":1,"round":self.generation,
                "answers":[{"key":questions.keys().next()?,"body":"<your answer>"}]});
            if self.paths.is_empty() {
                example["from"] = json!(self.revision.from);
                example["to"] = json!(self.revision.to);
            } else {
                example["files"] = json!(self.revision.files);
            }
            let path = world.state().ok()?.join("crit-answers.json");
            lines.push(format!("crit round {}\nTo answer questions, write {} atomically after rework. Use the next review's exact commits or unchanged files. Include only keys you answer. Do not run crit.\n{example}",self.generation,path.display()));
            record.last = Some(Round {
                id: self.generation.clone(),
                session: session.into(),
                revision: self.revision.clone(),
                questions,
            });
        }
        lock.save(&record).ok()?;
        Some(lines.join("\n"))
    }
}

fn open_comments(session: &str) -> Option<Vec<Value>> {
    let args = ["comments", "--json", "--session", session].map(OsString::from);
    let output = run::output_within(OsStr::new(CRIT), &args, &[], LIMIT).ok()?;
    if !output.succeeded() {
        return None;
    }
    serde_json::from_slice(&output.out).ok()
}
