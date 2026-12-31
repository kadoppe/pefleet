//! A worker can ask to end here. Only an inbox answer for this stop can do so.
use super::{Done, Work, stale};
use crate::effect::What;
use crate::event::{Facts, Origin};
use crate::{Config, Goal};
use serde_json::{Value, json};

impl crate::cards::Text {
    pub fn valid_for_no_pr(&self) -> bool {
        let link = |url: &String| {
            let Some(rest) = url.strip_prefix("https://") else {
                return false;
            };
            let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
            !host.is_empty()
                && host.split('.').all(|part| {
                    !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
                && !url.contains(char::is_whitespace)
                && !url.contains(char::is_control)
                && !url.contains(['\\', '<', '>', '"'])
        };

        self.wait_only.is_none()
            && self.more.iter().all(link)
            && self.options.is_empty()
            && self.yes.is_none()
            && [
                &self.title,
                &self.about,
                &self.decide,
                &self.recommend,
                &self.unsure,
            ]
            .into_iter()
            .all(|s| !s.chars().any(|c| c.is_control() && c != '\n'))
    }
}

impl Goal {
    /// The pipeline names the exact work the person can waive. A local addition
    /// to a shipped pipeline must not silently become optional.
    pub fn no_pr_plan(&self, config: &Config) -> Option<Value> {
        if !self.get("pull_request").is_null()
            || self.has_errand()
            || self.step_pos("finish-without-pr").is_some()
        {
            return None;
        }
        let start = self.step_idx();
        let last = self.step_count() - 1;
        let end = self.step(last)?;
        let here = self.step(start)?;
        let plan = here.get("no_pr");
        if start >= last
            || !end.is_gate()
            || end.name() != plan["gate"].as_str()?
            || end.is_only_if_asked()
            || end.flag("hold")
            || !end.get("approve_if").is_null()
            || (config.follows && config.follow_approves)
            || end
                .get("needs_review")
                .as_bool()
                .unwrap_or(config.needs_review)
        {
            return None;
        }
        let mut work = Vec::new();
        for i in start..last {
            let step = self.step(i)?;
            if !step.is_work() || !step.get("done_when").is_null() {
                return None;
            }
            work.push(json!([step.name(), step.get("checks")]));
        }
        if plan["work"].as_array()? != &work || plan["files"].as_array()?.is_empty() {
            return None;
        }
        Some(plan.clone())
    }

    pub fn no_pr_context(&self) -> Value {
        json!({"steps":self.get("steps"),"step":self.step_idx(),"token":self.get("token"),
            "started":self.get("step_started_at"),"branch":self.get("branch"),"repo":self.get("repo"),
            "base":self.get("base_commit"),"target":self.get("target"),"worktree":self.get("worktree")})
    }

    fn current_request(&self, config: &Config, request: &Value) -> bool {
        self.no_pr_plan(config).as_ref() == Some(&request["plan"])
            && request["context"] == self.no_pr_context()
            && request["revision"].as_str().is_some_and(|s| !s.is_empty())
            && (if request["card"].get("purpose").is_some() {
                crate::cards::Text::author(request["card"].clone(), true, self.text("purpose"))
            } else {
                crate::cards::Text::read(&request["card"], true)
            })
            .is_ok_and(|text| text.valid_for_no_pr())
            && request["evidence"]["commit"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
            && request["evidence"]["clean"] == true
    }
}

impl Work<'_> {
    pub(super) fn propose_no_pr(&mut self, id: &str, previous: &Value, request: &Value) -> Done {
        let g = self.goal(id);
        if g.get("status") != "running"
            || !g.get("check_run").is_null()
            || g.get("no_pr_request") != previous
            || !g.current_request(self.config, request)
            || request["revision"] == previous["revision"]
        {
            return Err(stale(id));
        }
        self.update(id, |g| g.set("no_pr_request", request.clone()));
        Ok(())
    }

    pub(super) fn stop_for_no_pr(&mut self, id: &str, facts: &Facts, token: &str) -> Done {
        let g = self.goal(id);
        let request = g.get("no_pr_request");
        let observed = facts.no_pr.as_ref().ok_or_else(|| stale(id))?;
        if observed["revision"] != request["revision"] {
            return Err(stale(id));
        }
        if !g.current_request(self.config, request) || observed["evidence"] != request["evidence"] {
            self.use_token(id, token)?;
            self.send(
                id,
                What::DeclareAgain,
                "The work changed. Check it again and submit a fresh proposal if no PR is needed.",
            );
            return Ok(());
        }
        let now = self.now;
        self.update(id, |g| {
            g.del(&["dialog_since", "idle_since", "check_state"]);
            g.enter_gate(now, &[]);
        });
        self.announce_gate(id);
        Ok(())
    }

    pub(super) fn answer_no_pr(
        &mut self,
        id: &str,
        request: &Value,
        since: &Value,
        evidence: &Value,
        feedback: Option<&str>,
    ) -> Done {
        let g = self.goal(id);
        if !g.at_no_pr()
            || g.get("gate_since") != since
            || g.get("no_pr_request") != request
            || g.has_errand()
        {
            return Err(stale(id));
        }
        let index = g.step_idx();
        let step = g.step(index).ok_or_else(|| stale(id))?.name();
        let expired = !g.current_request(self.config, request) || evidence != &request["evidence"];
        let feedback = if expired {
            Some("The evidence changed. Check the work and submit a fresh proposal if appropriate.")
        } else {
            feedback
        };
        let decision = if expired {
            "expired"
        } else if feedback.is_some() {
            "rejected"
        } else {
            "approved"
        };
        let now = self.now;
        let card = &request["card"];
        let record = json!({"revision":request["revision"],"step":step,"at":now,"source":"inbox",
            "decision":decision,"commit":request["evidence"]["commit"],"reason":card["about"],
            "links":card["more"],"plan":request["plan"],"feedback":feedback});
        self.update(id, |g| g.push("no_pr_decisions", record.clone()));
        if let Some(why) = feedback {
            self.queue.reject(
                id,
                index,
                why,
                self.config,
                now,
                &Origin {
                    source: "inbox".into(),
                    via: "cli".into(),
                },
            );
            self.update(id, |g| g.del(&["no_pr_request"]));
            self.log(format!(
                "REJECT {id}: proposal to finish without a PR {decision}"
            ));
        } else {
            self.update(id, |g| {
                g.leave_stop();
                g.del(&[
                    "no_pr_request",
                    "gate_since",
                    "token",
                    "released",
                    "check_state",
                ]);
                g.drop_instructions(None);
                g.enter_done(now);
            });
            self.after_advance(id);
        }
        Ok(())
    }
}
