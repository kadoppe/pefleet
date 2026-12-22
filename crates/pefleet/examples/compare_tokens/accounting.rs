//! One pair of single-step goals and one independent session directing two subagents.
use std::path::Path;

use pefleet::drivers::{Found, Harness, Request};
use pefleet::settings::Settings;
use pefleet_kernel::usage::{GoalUsage, Tokens, Usage};
use serde_json::{Value, json};

pub fn compare(report: &str, projects: &Path, dir: &Path) -> Value {
    json!({"pefleet": pair(report), "directed": directed(projects, dir)})
}

fn pair(report: &str) -> Option<Usage> {
    let mut pair = GoalUsage {
        complete: true,
        steps: Vec::new(),
    };
    let mut expected = vec!["red", "blue"];
    for line in report.lines() {
        let goal: Value = serde_json::from_str(line).ok()?;
        let id = goal["goal"].as_str()?;
        expected.remove(expected.iter().position(|name| *name == id)?);
        let [step] = goal["steps"].as_array()?.as_slice() else {
            return None;
        };
        if goal["status"] != "done" || goal["tokens_complete"] != true || step["step"] != "main" {
            return None;
        }
        let used: Usage = serde_json::from_value(step["tokens"].clone()).ok()?;
        if used.is_empty() {
            return None;
        }
        pair.steps.push((id.into(), Some(used)));
    }
    if !expected.is_empty() {
        return None;
    }
    pair.total()
}

// The first user message marks the whole session. The same driver that serves
// times counts the child sessions and repeated answer records for us.
fn directed(projects: &Path, dir: &Path) -> Option<Usage> {
    let values = [("PEFLEET_TRANSCRIPT_ROOT".into(), projects.into())];
    let settings = Settings::from_values(dir.into(), values.into()).ok()?;
    let request = Request {
        dir,
        token: "compare-pair",
    };
    let Found::Used(used) = settings.claude().usage(&[request]).pop()? else {
        return None;
    };
    if used.is_empty() {
        return None;
    }
    Some(
        used.into_iter()
            .map(|(model, t)| {
                (
                    model,
                    Tokens {
                        input: t.input,
                        cache_write: t.cache_write,
                        cache_read: t.cache_read,
                        output: t.output,
                    },
                )
            })
            .collect(),
    )
}
