//! A pipeline file as it is put together. Most are a list of steps. One of the person's own can instead name a pipeline
//! that comes with pefleet as its base, and say only what differs. Then the base comes from the files of the pefleet that
//! runs, so that a new release reaches it. The kernel's `pipelines.rs` puts the two together. This finds the files, and
//! says where each step comes from.

use std::fs;
use std::path::{Path, PathBuf};

use pefleet_kernel::json::items;
use pefleet_kernel::pipelines::{Composed, From, base_name, compose, has_base};
use pefleet_kernel::problems::{problems, unknown_keys};
use pefleet_kernel::text::visible;
use serde_json::{Value, json};

use crate::files;
use crate::settings::Settings;

/// The steps of a pipeline, and its base if it has one
#[derive(Debug)]
pub struct Pipeline {
    pub steps: Value,
    pub base: Option<Based>,
}

/// The base of a pipeline, and how the two were put together
#[derive(Debug)]
pub struct Based {
    pub name: String,
    pub file: PathBuf,
    pub composed: Composed,
}

/// The steps in the content of a pipeline file. A list is as it is: that is for the caller to judge. Each line of an
/// error says what does not fit.
pub fn put_together(
    settings: &Settings,
    file: &Path,
    content: Value,
) -> Result<Pipeline, Vec<String>> {
    if !has_base(&content) {
        return Ok(Pipeline {
            steps: content,
            base: None,
        });
    }
    let shown = files::described(settings, "pipelines", file);
    let failed = |lines: Vec<String>| {
        lines
            .into_iter()
            .map(|line| format!("{shown}: {line}"))
            .collect::<Vec<_>>()
    };
    if !files::is_own(settings, "pipelines", file) {
        let own = settings.home.join("pipelines");
        return Err(failed(vec![format!(
            "only a pipeline of your own, in {}, can have a base. Write out all of its steps here",
            own.display()
        )]));
    }
    let name = base_name(&content).map_err(|why| failed(vec![why]))?;
    let shipped = shipped(settings);
    let Some(base_file) = Some(settings.dir.join("pipelines").join(format!("{name}.json")))
        .filter(|path| files::is_pipeline_name(name) && path.is_file())
    else {
        return Err(failed(vec![format!(
            "pefleet has no pipeline {} (it has: {}). Only those that come with pefleet can be a base",
            visible(name),
            shipped.join(", ")
        )]));
    };
    let base = match files::documents(&base_file).as_deref() {
        Some([base]) => base.clone(),
        _ => {
            let why = format!("cannot read the base {}", base_file.display());
            return Err(failed(vec![why]));
        }
    };
    let composed = compose(name, &base, &content).map_err(failed)?;
    // What the difference has added has to fit as well as a whole pipeline.
    let mut wrong = unknown_keys(&composed.steps);
    let queue = json!({"version": 1, "goals": [{"id": "x", "prompt": "x", "status": "pending", "steps": composed.steps}]});
    match problems(&queue) {
        Ok(lines) => wrong.extend(
            lines
                .iter()
                .map(|line| line.strip_prefix("x: ").unwrap_or(line).to_string()),
        ),
        Err(why) => wrong.push(why),
    }
    if !wrong.is_empty() {
        let theirs = files::described(settings, "pipelines", &base_file);
        return Err(failed(
            wrong
                .into_iter()
                .map(|line| format!("put together with {theirs}: {line}"))
                .collect(),
        ));
    }
    Ok(Pipeline {
        steps: composed.steps.clone(),
        base: Some(Based {
            name: name.into(),
            file: base_file,
            composed,
        }),
    })
}

/// What a person can do when a pipeline does not fit its base any more
pub fn repair(file: &Path) -> String {
    format!(
        "change {}, or write out all of its steps there in place of the base",
        file.display()
    )
}

/// The names of the pipelines that come with pefleet
fn shipped(settings: &Settings) -> Vec<String> {
    let files = fs::read_dir(settings.dir.join("pipelines"))
        .into_iter()
        .flatten()
        .flatten();
    let mut names: Vec<String> = files
        .filter_map(|entry| {
            Some(
                entry
                    .file_name()
                    .to_str()?
                    .strip_suffix(".json")?
                    .to_string(),
            )
        })
        .filter(|name| files::is_pipeline_name(name))
        .collect();
    names.sort();
    names
}

/// The person's own pipelines in `$PEFLEET_HOME/pipelines`, each with its file and its steps, or why they do not fit
/// together with the base. One that cannot be read is left out: `add` says why.
pub fn own(settings: &Settings) -> Vec<(String, PathBuf, Result<Pipeline, Vec<String>>)> {
    let found = fs::read_dir(settings.home.join("pipelines"));
    let mut paths: Vec<PathBuf> = found
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    let paths = paths
        .into_iter()
        .filter(|path| path.extension().is_some_and(|it| it == "json"));
    paths
        .filter_map(|path| {
            let name = path.file_stem()?.to_string_lossy().into_owned();
            let content = match files::documents(&path).as_deref() {
                Some([content]) => content.clone(),
                _ => return None,
            };
            let pipeline = put_together(settings, &path, content);
            Some((name, path, pipeline))
        })
        .collect()
}

/// Where the steps of a pipeline with a base come from, one line each. Nothing for one without.
pub fn told(settings: &Settings, name: &str, file: &Path, pipeline: &Pipeline) -> Vec<String> {
    let Some(base) = &pipeline.base else {
        return Vec::new();
    };
    let mine = files::described(settings, "pipelines", file);
    let theirs = files::described(settings, "pipelines", &base.file);
    let mut lines = vec![format!("{name} is {mine}, on top of {theirs}:")];
    let parts = &base.composed.parts;
    let width = parts
        .iter()
        .map(|part| part.step.chars().count())
        .max()
        .unwrap_or(0);
    for part in parts {
        let from = match &part.from {
            From::Base => "pefleet's".to_string(),
            From::Changed(said) => format!("pefleet's, with yours: {}", said.join(", ")),
            From::Inserted { after } => format!("yours, after {after}"),
        };
        lines.push(visible(&format!("  {:width$}  {from}", part.step)));
    }
    if !base.composed.left_out.is_empty() {
        let left_out = base.composed.left_out.join(", ");
        lines.push(visible(&format!(
            "Already in pefleet's {}, so take it out of yours: {left_out}",
            base.name
        )));
    }
    lines
}

/// Read the installed lists once for doctor's comparison with local lists.
pub fn installed(settings: &Settings) -> Vec<(String, Value)> {
    shipped(settings)
        .into_iter()
        .filter_map(|name| {
            let file = settings.dir.join("pipelines").join(format!("{name}.json"));
            let mut docs = files::documents(&file)?;
            if docs.len() != 1 {
                return None;
            }
            Some((name, docs.pop()?))
        })
        .collect()
}

/// A list has no record of its origin. Prefer a matching file name, then the
/// closest set of steps. Do not guess between equally close relatives.
pub fn possible_copy(
    name: &str,
    pipeline: &Pipeline,
    installed: &[(String, Value)],
) -> Vec<String> {
    if pipeline.base.is_some() {
        return Vec::new();
    }
    let local = items(&pipeline.steps);
    let matching = |step: &Value| {
        local.iter().find(|own| {
            own["name"] == step["name"] && (own["type"] == "gate") == (step["type"] == "gate")
        })
    };
    let mut candidates = Vec::new();
    for (base, steps) in installed {
        let steps = items(steps);
        let common = steps.iter().filter(|step| matching(step).is_some()).count();
        let same = name == base;
        if common == 0 {
            continue;
        }
        if !same {
            let majority = common * 2 > steps.len().max(local.len());
            let shared_prompt = steps.iter().any(|step| {
                step["prompt_file"].is_string()
                    && matching(step).is_some_and(|own| own["prompt_file"] == step["prompt_file"])
            });
            if common < 2 || !majority || !shared_prompt {
                continue;
            }
        }
        let distance = steps.len() + local.len() - 2 * common;
        candidates.push(((!same, distance), base, steps));
    }
    candidates.sort_by_key(|entry| entry.0);
    let Some(&(score, base, steps)) = candidates.first() else {
        return Vec::new();
    };
    if candidates.get(1).is_some_and(|other| other.0 == score) {
        return Vec::new();
    }

    let mut lines = vec![visible(&format!(
        "{name} looks like a copy of pefleet's {base}. Compare before switching to base."
    ))];
    for step in steps {
        let Some(id) = step["name"].as_str() else {
            continue;
        };
        let Some(own) = matching(step) else {
            lines.push(visible(&format!("  missing step {id}")));
            continue;
        };
        for key in ["checks", "watch", "watch_checks"] {
            let missing: Vec<_> = items(&step[key])
                .iter()
                .filter_map(program)
                .filter(|run| {
                    !items(&own[key])
                        .iter()
                        .filter_map(program)
                        .any(|other| other == *run)
                })
                .collect();
            if !missing.is_empty() {
                lines.push(visible(&format!(
                    "  {id} lacks {key}: {}",
                    missing.join(", ")
                )));
            }
        }
    }
    lines
}

fn program(entry: &Value) -> Option<&str> {
    entry.as_str().or_else(|| entry["run"].as_str())
}
