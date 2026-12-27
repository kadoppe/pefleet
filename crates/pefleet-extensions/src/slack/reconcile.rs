//! Reconstruct the outstanding questions from current evidence every pass.
use super::*;
use rules::field;

pub(super) struct Candidate {
    source: Source,
    versions: BTreeMap<String, String>,
    request: rules::Request,
}

fn question(q: &Route, outcome: &str, link: &str, issue: &str, add: bool) -> Value {
    let queue = &q.queue;
    let more = if issue.is_empty() {
        json!([link])
    } else {
        json!([link, issue])
    };
    let (title, decide, recommend) = if add {
        (
            format!("Add “{outcome}” as a goal?"),
            "Yes adds the verified issue with the queue defaults. A worker may start immediately.",
            "Add if the scope matches. The issue passes trust checks and has not been taken here.",
        )
    } else {
        (
            format!("Save a private draft for “{outcome}”?"),
            "Yes saves only a local draft. Admission needs separate approval.",
            "Keep a draft to check existing goals. No matching eligible issue was verified.",
        )
    };
    json!({"title":title,"about":format!("Queue {queue}. A person mentioned you on Slack. Check the requested scope at the source."),"decide":format!("{decide} No dismisses this request. Neither posts a reply or files an issue."),"recommend":recommend,"unsure":"Other issues or unlinked goals may overlap.","more":more})
}

impl Listener {
    fn retire(&self, o: &Offer, why: &str) -> ResultOf<()> {
        let q = self
            .config
            .channels
            .get(&o.channel)
            .ok_or("restore previous mapping")?;
        let status = self.call(q, &["card", "--state", &o.name], Value::Null)?;
        if status["state"] == "closed" || status["state"] == "none" {
            return Ok(());
        }
        self.action(
            q,
            &o.name,
            json!({"op":"retire","revision":o.revision,"evidence":o.evidence,"report":why}),
        )?;
        Ok(())
    }
    pub(super) fn retire_all(&self, state: &mut State, why: &str) -> ResultOf<()> {
        self.recover(state)?;
        self.dismissals(state)?;
        for o in state.open.values() {
            self.retire(o, why)?;
        }
        state.open.clear();
        self.store(state)
    }
    // No applies to the reviewed outcome even when the tracker or provider
    // cannot answer. A later yes is never acted on here.
    pub(super) fn dismissals(&self, state: &mut State) -> ResultOf<()> {
        for (key, o) in state.open.clone() {
            let q = self
                .config
                .channels
                .get(&o.channel)
                .ok_or("restore previous mapping")?;
            let status = self.call(q, &["card", "--state", &o.name], Value::Null)?;
            if !matches!(field(&status, "state"), "answered" | "taken") {
                continue;
            }
            let answer = self.call(
                q,
                &["card", "--take", &o.name, "--to", "mentions-listener"],
                Value::Null,
            )?;
            if answer["answer"] != "no" {
                continue;
            }
            let offer = state.open.get_mut(&key).expect("current question");
            offer.prepared = Some("dismiss".into());
            offer.draft = None;
            self.store(state)?;
            self.action(
                q,
                &o.name,
                json!({"op":"dismiss","revision":o.revision,"evidence":o.evidence,"report":"Dismissed. No work added."}),
            )?;
            state.open.remove(&key);
            state.decisions.insert(key, format!("{}.dismiss", o.reason));
            self.store(state)?;
        }
        Ok(())
    }
    // A reported action already happened. Recover it even if the message was
    // subsequently removed, access was revoked or the listener was disabled.
    pub(super) fn recover(&self, state: &mut State) -> ResultOf<()> {
        for (key, o) in state.open.clone() {
            let Some(action) = o.prepared else { continue };
            let q = self
                .config
                .channels
                .get(&o.channel)
                .ok_or("restore previous mapping")?;
            let status = self.call(q, &["card", "--state", &o.name], Value::Null)?;
            match field(&status, "state") {
                "closed" => {
                    let receipt = self.action(
                        q,
                        &o.name,
                        json!({"op":"receipt","revision":o.revision,"evidence":o.evidence}),
                    )?;
                    if receipt["result"] == action {
                        if let Some(draft) = o.draft {
                            state.drafts.insert(o.name, draft);
                        }
                        state
                            .decisions
                            .insert(key.clone(), format!("{}.{}", o.reason, action));
                    }
                    state.open.remove(&key);
                    self.store(state)?;
                }
                "none" => return Err("missing receipt, inspect queue and restore cards"),
                _ => {}
            }
        }
        Ok(())
    }
    // If a provider budget allowed only the first read, use the next
    // interval for the final check. Never persist a request body or use
    // cached evidence to create a question or to authorize an action.
    pub(super) fn resume(&self, state: &mut State) -> ResultOf<()> {
        for (key, c) in std::mem::take(&mut state.deferred) {
            if !self.active() {
                return Err("disabled");
            }
            if state.open.contains_key(&key)
                && c.versions.keys().all(|k| state.pending.contains_key(k))
            {
                match self.review(state, &key, &c, true) {
                    Err("rate") => {
                        state.deferred.insert(key, c);
                    }
                    Err(e @ ("wrong installation" | "disabled")) => return Err(e),
                    _ => {}
                }
                self.store(state)?;
            }
        }
        Ok(())
    }
    fn candidates(
        &self,
        state: &mut State,
        blocked: &mut BTreeMap<String, &'static str>,
    ) -> ResultOf<BTreeMap<String, Candidate>> {
        let mut groups = BTreeMap::new();
        let mut sources: Vec<_> = state.pending.clone().into_iter().collect();
        let n = sources.partition_point(|(key, _)| key <= &state.last_read);
        sources.rotate_left(n);
        for (key, mut s) in sources {
            if !self.active() {
                return Err("disabled");
            }
            let message = match self.fetch(&s) {
                Ok(Some(m)) => {
                    state.last_read = key.clone();
                    m
                }
                Err(e @ ("wrong installation" | "disabled")) => return Err(e),
                Ok(None) => {
                    *state.ignored.entry("v2.source.missing".into()).or_default() += 1;
                    state.pending.remove(&key);
                    continue;
                }
                Err(e) => {
                    blocked.insert(key, e);
                    continue;
                }
            };
            s.root = message["thread_ts"].as_str().unwrap_or(&s.ts).to_owned();
            s.author = field(&message, "user").to_owned();
            state.pending.insert(key.clone(), s.clone());
            let q = self.config.channels.get(&s.channel).ok_or("binding")?;
            let mut needed = false;
            let requests = rules::requests(&self.config, q, &message);
            let requests_empty = requests.is_empty();
            if requests_empty {
                *state.ignored.entry("v2.noise".into()).or_default() += 1;
            }
            for r in requests {
                let group = hash(&json!([
                    state.key,
                    self.config.team,
                    self.config.user,
                    s.channel,
                    s.root,
                    s.author,
                    q.home,
                    r.material
                ]));
                if state.decisions.contains_key(&group) {
                    continue;
                }
                needed = true;
                let candidate = groups.entry(group).or_insert_with(|| Candidate {
                    source: s.clone(),
                    versions: BTreeMap::new(),
                    request: r,
                });
                candidate.versions.insert(key.clone(), version(&message));
            }
            if !needed
                && (requests_empty
                    || self.clock().saturating_sub(
                        s.ts.get(..10)
                            .and_then(|v| v.parse().ok())
                            .unwrap_or_default(),
                    ) > 86400)
            {
                state.pending.remove(&key);
            }
        }
        Ok(groups)
    }
    pub(super) fn reconcile(&self, state: &mut State) -> ResultOf<()> {
        let mut blocked = BTreeMap::new();
        let mut groups = self.candidates(state, &mut blocked)?;
        for (ch, scan) in &mut state.scans {
            scan.blocked = blocked
                .keys()
                .filter(|key| state.pending[*key].channel == *ch)
                .count();
        }
        let mut problem = blocked
            .values()
            .next()
            .map(|_| "one or more sources unavailable");
        for (k, o) in state.open.clone() {
            if let Some(why) = o.sources.iter().find_map(|s| blocked.get(s)) {
                groups.remove(&k);
                if matches!(*why, "rate" | "unavailable") {
                    continue;
                }
                self.retire(&o, "Source unavailable. No new action.")?;
                state.open.remove(&k);
            } else if !groups.contains_key(&k) {
                self.retire(&o, "Request changed or unavailable. No new action.")?;
                state.open.remove(&k);
            }
        }
        for (key, mut candidate) in groups {
            if !self.active() {
                return Err("disabled");
            }
            if let Err(e) = self.review(state, &key, &candidate, false) {
                if matches!(e, "wrong installation" | "disabled") {
                    return Err(e);
                }
                if e == "rate" && state.open.contains_key(&key) {
                    candidate.request.material.clear();
                    state.deferred.insert(key, candidate);
                }
                problem = Some(e);
            }
            self.store(state)?;
        }
        problem.map_or(Ok(()), Err)
    }
    fn review(&self, state: &mut State, key: &str, c: &Candidate, resuming: bool) -> ResultOf<()> {
        let s = &c.source;
        let q = &self.config.channels[&s.channel];
        let r = &c.request;
        let mut basis = json!({"route":"draft"});
        if let Some(url) = &r.url {
            let observed = self
                .action(q, "candidate", json!({"op":"preview","url":url}))
                .unwrap_or_default();
            if (r.reason == "issue.explicit"
                || (r.reason == "request.action"
                    && r.outcome.eq_ignore_ascii_case(field(&observed, "title"))))
                && (observed["route"] == "tracked"
                    || observed["route"] == "add" && rules::safe(field(&observed, "title")))
            {
                basis = observed
            }
        }
        let add = basis["route"] == "add";
        let tracked = basis["route"] == "tracked";
        let outcome = if add {
            field(&basis, "title")
        } else if !r.outcome.is_empty() {
            &r.outcome
        } else {
            "Clarify the requested change"
        };
        let evidence = hash(&json!([
            2,
            state.key,
            self.binding,
            self.generation,
            c.versions,
            basis
        ]));
        if resuming
            && state
                .open
                .get(key)
                .is_none_or(|o| o.evidence != evidence || o.revision.is_empty())
        {
            return Ok(());
        }
        if let Some(o) = state.open.get(key)
            && o.evidence != evidence
        {
            self.retire(
                o,
                if tracked {
                    "Issue already taken. No duplicate added."
                } else {
                    "Evidence changed. Review again."
                },
            )?;
            state.open.remove(key);
        }
        if tracked {
            let name = format!("seen-{}", &key[..22]);
            let by = field(&basis, "by");
            let report = if !by.is_empty()
                && by
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            {
                format!("Already taken by {by}. No duplicate added.")
            } else {
                "Already taken. No duplicate added.".into()
            };
            let card = json!({"title":outcome,"about":q.queue,"decide":"Already tracked.","recommend":"Check the existing goal.","unsure":"Completion is unverified.","more":[self.link(s)?]});
            self.action(
                q,
                &name,
                json!({"op":"covered","card":card,"report":report}),
            )?;
            state
                .decisions
                .insert(key.into(), "v2.issue.tracked".into());
            return Ok(());
        }
        if state.open.get(key).is_none_or(|o| o.revision.is_empty()) {
            let link = self.link(s)?;
            let card = question(q, outcome, &link, r.url.as_deref().unwrap_or_default(), add);
            if !state.open.contains_key(key) {
                state.serial += 1;
                let name = format!("ask-{}", &hash(&json!([key, state.serial]))[..22]);
                state.open.insert(
                    key.into(),
                    Offer {
                        name,
                        channel: s.channel.clone(),
                        evidence: evidence.clone(),
                        revision: String::new(),
                        reason: format!("v2.{}.{}", r.reason, field(&basis, "route")),
                        prepared: None,
                        draft: None,
                        sources: c.versions.keys().cloned().collect(),
                    },
                );
                self.store(state)?;
            }
            let offer = state.open.get_mut(key).expect("reserved question");
            let reply = self.action(
                q,
                &offer.name,
                json!({"op":"offer","basis":basis,"card":card,"evidence":evidence}),
            )?;
            offer.revision = reply["revision"].as_str().ok_or("missing revision")?.into();
            return Ok(());
        }
        let o = state.open[key].clone();
        let name = &o.name;
        let status = self.call(q, &["card", "--state", name], Value::Null)?;
        match field(&status, "state") {
            "answered" | "taken" => {}
            "open" => return Ok(()),
            "closed" | "none" => {
                if o.prepared.is_some() {
                    return self.recover(state);
                }
                state.open.remove(key);
                return Ok(());
            }
            _ => return Err("card unavailable"),
        }
        let answer = self.call(
            q,
            &["card", "--take", name, "--to", "mentions-listener"],
            Value::Null,
        )?;
        let (action, report) = match field(&answer, "answer") {
            "yes" if add => (
                "add",
                format!("Added {} from the verified issue.", field(&basis, "id")),
            ),
            "yes" => (
                "draft",
                format!(
                    "Saved private draft {name}. Review it with slack/mentions drafts before separate intake."
                ),
            ),
            "no" => ("dismiss", "Dismissed. No work added.".into()),
            _ => (
                "retire",
                "No action. Only a current yes can approve this request.".into(),
            ),
        };
        if answer["fit"] != "now" {
            return Err("stale card");
        }
        let verify = || -> ResultOf<fs::File> {
            if action == "add" || action == "draft" {
                self.auth()?;
                for (message, expected) in &c.versions {
                    let current = self
                        .fetch(&state.pending[message])?
                        .ok_or("source unavailable")?;
                    if version(&current) != *expected {
                        return Err("source changed");
                    }
                }
            }
            let guard = local::lock(&self.dir.join("commit.lock"))?;
            if !self.active() {
                return Err("disabled");
            }
            Ok(guard)
        };
        let draft = if action == "draft" {
            let reference = match &r.url {
                Some(url) => url.clone(),
                None => self.link(s)?,
            };
            Some(format!("{} / {outcome} / {reference}", q.queue))
        } else {
            None
        };
        let pending = state.open.get_mut(key).expect("existing offer");
        pending.prepared = Some(action.into());
        pending.draft = draft.clone();
        self.store(state)?;
        let request = json!({"op":action,"revision":o.revision,"basis":basis,"report":report,"url":r.url,"home":local::identity(&q.home)?});
        let result = if action == "add" {
            let mut refused = None;
            let result = run::guarded_add(
                self.program.as_os_str(),
                &q.cwd,
                &q.home,
                name,
                &request.to_string(),
                || match verify() {
                    Ok(g) => Some(g),
                    Err(e) => {
                        refused = Some(e);
                        None
                    }
                },
            );
            if let Some(e) = refused {
                return Err(e);
            }
            match result {
                Ok(true) => Ok(Value::Null),
                _ => Err("not confirmed"),
            }
        } else {
            let _guard = verify()?;
            self.action(q, name, request)
        };
        if result.is_err() {
            self.recover(state)?;
            if !state.open.contains_key(key) {
                return Ok(());
            }
            self.retire(
                &o,
                "Decision changed or add unconfirmed. Check the queue before retrying.",
            )?;
            state.open.remove(key);
            return Err("check queue");
        }
        if let Some(draft) = draft {
            state.drafts.insert(name.clone(), draft);
        }
        state.open.remove(key);
        state
            .decisions
            .insert(key.into(), format!("{}.{}", o.reason, action));
        Ok(())
    }
}

fn version(message: &Value) -> String {
    hash(&json!([
        message["thread_ts"],
        message["user"],
        message["ts"],
        message["text"],
        message["edited"],
        message["blocks"]
    ]))
}
