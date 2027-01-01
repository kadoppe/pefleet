//! Repetitions in one possible start request. Keep private words and names inside this call.
mod input;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use pefleet_kernel::pipelines::{base_name, compose, has_base};
use pefleet_kernel::problems::{problems, unknown_keys};
use pefleet_kernel::{Goal, Queue};
use serde_json::{Value, json};

use super::{FIXED, Layer, Part, alternative, selected_line, testing_item};
use crate::{files, settings::Settings, store};

type Index = BTreeMap<usize, Vec<String>>;
type Layers = Vec<(String, Rc<Index>, bool)>;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Scope {
    Preview,
    Shipped(String, String),
    Pipeline(usize, usize),
    Saved(usize, usize, bool),
}

fn describe(scopes: BTreeSet<Scope>) -> String {
    let mut shipped = Vec::new();
    let mut pipelines = Vec::new();
    let mut saved = Vec::new();
    let mut main = Vec::new();
    for scope in scopes {
        match scope {
            Scope::Preview => return "this step".into(),
            Scope::Shipped(name, step) => shipped.push((name, step)),
            Scope::Pipeline(p, i) => pipelines.push(format!("{p} step {i}")),
            Scope::Saved(g, i, true) => saved.push(format!("{g} step {i}")),
            Scope::Saved(g, _, false) => main.push(g.to_string()),
        }
    }
    let mut hints = Vec::new();
    if let Some(((name, step), more)) = shipped.split_first() {
        let mut hint = format!("pefleet preview --pipeline {name} --step {step}");
        if !more.is_empty() {
            let also = more
                .iter()
                .map(|(p, s)| format!("{p}/{s}"))
                .collect::<Vec<_>>();
            hint += &format!(" (also {})", also.join(", "));
        }
        hints.push(hint);
    }
    if !pipelines.is_empty() {
        hints.push(format!(
            "pipeline in name order {}: pefleet preview --pipeline NAME --step STEP",
            pipelines.join(", ")
        ));
    }
    if !saved.is_empty() {
        hints.push(format!(
            "unfinished goal {}: pefleet preview ID --step STEP",
            saved.join(", ")
        ));
    }
    if !main.is_empty() {
        hints.push(format!(
            "unfinished goal {}: pefleet preview ID",
            main.join(", ")
        ));
    }
    hints.join("; ")
}

#[derive(Default)]
struct Comparison {
    // Intern complete instructions. Never print a key or persist this table.
    words: HashMap<String, usize>,
    rules: HashMap<PathBuf, Rc<Index>>,
    prompts: HashMap<(String, Option<&'static str>), Rc<Index>>,
    // Cached indexes live as long as this table. Their addresses identify a set
    // of inputs within this run only. They never determine display order.
    layouts: HashMap<Vec<(String, *const Index)>, usize>,
    scopes: Vec<BTreeSet<Scope>>,
    found: BTreeMap<(Vec<String>, usize), Vec<usize>>,
    incomplete: bool,
}

fn item(line: &str) -> Option<&str> {
    let (marker, rest) = line.split_once(' ')?;
    (matches!(marker, "-" | "*" | "+")
        || marker
            .strip_suffix('.')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
    .then(|| rest.trim_start())
}

// Keep continuations with their conditions. Do not compare fragments of an instruction.
fn index(
    s: &Settings,
    words: &mut HashMap<String, usize>,
    text: &str,
    selection: Option<&str>,
    offset: usize,
) -> Index {
    let mut result = Index::new();
    let mut paragraph = String::new();
    let (mut start, mut end) = (0, 0);
    let mut fence: Option<(char, usize)> = None;
    let mut comment = false;
    for (i, raw) in text.lines().chain([""]).enumerate() {
        if s.stopped() {
            return Index::new();
        }
        let Some(line) = selected_line(raw, selection) else {
            continue;
        };
        let line = line.trim();
        let marker = line
            .chars()
            .next()
            .filter(|c| matches!(c, '`' | '~'))
            .map(|ch| (ch, line.len() - line.trim_start_matches(ch).len()))
            .filter(|(_, n)| *n >= 3);
        let skip = fence.is_some()
            || marker.is_some()
            || comment
            || line.starts_with("<!--")
            || line.starts_with(['#', '>'])
            || line.is_empty()
            || line == "---";
        if let Some((ch, n)) = fence {
            if line.len() >= n && line.trim_matches(ch).is_empty() {
                fence = None;
            }
        } else if comment || line.starts_with("<!--") {
            comment = !line.contains("-->");
        } else {
            fence = marker;
        }
        let bullet = item(line);
        if (skip || bullet.is_some()) && !paragraph.is_empty() {
            let unit = paragraph.trim();
            if !unit.ends_with([':', '：'])
                && (unit
                    .split_whitespace()
                    .filter(|w| w.contains(char::is_alphanumeric))
                    .nth(1)
                    .is_some()
                    || (unit.ends_with(['。', '！', '？']) && unit.contains(char::is_alphabetic)))
            {
                let next = words.len();
                let id = *words.entry(unit.to_owned()).or_insert(next);
                let range = if start == end {
                    start.to_string()
                } else {
                    format!("{start}-{end}")
                };
                result.entry(id).or_default().push(range);
            }
            paragraph.clear();
        }
        if !skip {
            end = i + offset + 1;
            if paragraph.is_empty() {
                start = end;
            } else {
                paragraph.push('\n');
            }
            paragraph.push_str(bullet.unwrap_or(line));
        }
    }
    result
}

fn roots(s: &Settings) -> impl Iterator<Item = &Path> {
    [
        Some(s.home.as_path()),
        s.project.dir.as_deref(),
        Some(s.dir.as_path()),
    ]
    .into_iter()
    .flatten()
}

fn first<'a>(s: &'a Settings, kind: &str, name: &str) -> io::Result<Option<(&'a Path, File)>> {
    for root in roots(s) {
        if let Some(file) = input::open(root, kind, name)? {
            return Ok(Some((root, file)));
        }
    }
    Ok(None)
}

fn document(file: File) -> Option<Value> {
    let text = input::text(file).ok()?;
    serde_json::from_slice(store::without_mark(text.as_bytes())).ok()
}

// Follow open_pipeline's shadowing and validation without reopening paths after checking them.
fn pipeline(s: &Settings, name: &str) -> Option<Queue> {
    let (root, file) = first(s, "pipelines", &format!("{name}.json")).ok()??;
    let mut steps = document(file)?;
    if has_base(&steps) {
        if root != s.home {
            return None;
        }
        let base = base_name(&steps).ok()?;
        if !files::is_pipeline_name(base) {
            return None;
        }
        let shipped = document(input::open(&s.dir, "pipelines", &format!("{base}.json")).ok()??)?;
        steps = compose(base, &shipped, &steps).ok()?.steps;
    }
    if !unknown_keys(&steps).is_empty() {
        return None;
    }
    let queue =
        json!({"version":1,"goals":[{"id":"x","prompt":"x","status":"pending","steps":steps}]});
    if !problems(&queue).ok()?.is_empty() {
        return None;
    }
    Queue::from_json(queue).ok()
}

fn public_step(step: &str) -> bool {
    matches!(
        step,
        "main" | "requirements" | "design" | "impl" | "split" | "pr" | "verify" | "suite" | "land"
    )
}

impl Comparison {
    fn rule(&mut self, s: &Settings, root: &Path, name: &str) -> io::Result<Rc<Index>> {
        if name.contains('/') {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let key = root.join(name);
        if let Some(index) = self.rules.get(&key) {
            return Ok(index.clone());
        }
        let entries = match input::open(root, "rules", name)? {
            Some(file) => index(s, &mut self.words, &input::text(file)?, None, 0),
            None => Index::new(),
        };
        let entries = Rc::new(entries);
        self.rules.insert(key, entries.clone());
        Ok(entries)
    }

    fn prompt(
        &mut self,
        s: &Settings,
        g: &Goal,
        at: usize,
        name: &str,
    ) -> io::Result<Option<Rc<Index>>> {
        let Some((root, file)) = first(s, "prompts", name)? else {
            return Ok(None);
        };
        if root != s.dir {
            return Ok(None);
        }
        let mut failed = false;
        let selected = alternative(s, Path::new(name), || {
            testing_item(g, at, |later| match first(s, "prompts", later) {
                Ok(Some((root, _))) if root == s.dir => Some(later.into()),
                Err(_) => {
                    failed = true;
                    None
                }
                _ => None,
            })
        });
        if failed {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let key = (name.to_owned(), selected);
        if let Some(index) = self.prompts.get(&key) {
            return Ok(Some(index.clone()));
        }
        let entries = Rc::new(index(s, &mut self.words, &input::text(file)?, selected, 0));
        self.prompts.insert(key, entries.clone());
        Ok(Some(entries))
    }

    fn compare(&mut self, s: &Settings, g: &Goal, at: usize, scope: Scope) {
        let Some(step) = g.step(at).filter(|step| step.is_work()) else {
            return;
        };
        let name = step.name();
        let mut layers = Vec::new();
        for (owner, root) in [
            ("project", s.project.dir.as_deref()),
            ("personal", Some(s.home.as_path())),
        ] {
            let Some(root) = root else { continue };
            for (kind, file) in ["common", "step"].into_iter().zip(files::rule_names(&name)) {
                match self.rule(s, root, &file) {
                    Ok(index) if !index.is_empty() => {
                        layers.push((format!("{owner} {kind}"), index, true))
                    }
                    Ok(_) => (),
                    Err(_) => self.incomplete = true,
                }
            }
        }
        if layers.is_empty() {
            return;
        }
        if let Some(prompt) = step.get("prompt_file").as_str().filter(|p| !p.is_empty()) {
            match self.prompt(s, g, at, prompt) {
                Ok(Some(index)) => {
                    layers.push((prompt_label(prompt), index, false));
                }
                Err(_) => self.incomplete = true,
                _ => (),
            }
        }
        self.compare_layers(s, scope, layers);
    }

    fn compare_layers(&mut self, s: &Settings, scope: Scope, mut layers: Layers) {
        if !layers
            .iter()
            .any(|(_, entry, rule)| *rule && !entry.is_empty())
        {
            return;
        }
        let key = layers
            .iter()
            .map(|(name, entry, _)| (name.clone(), Rc::as_ptr(entry)))
            .collect();
        let group = self.scopes.len();
        if let Some(&existing) = self.layouts.get(&key) {
            self.scopes[existing].insert(scope);
            return;
        }
        self.layouts.insert(key, group);
        self.scopes.push([scope].into());
        layers.push((
            "ground rules".into(),
            Rc::new(index(s, &mut self.words, &FIXED.join("\n"), None, 4)),
            false,
        ));
        // Look up the smaller sets in the larger ones, even for a very large common rule.
        layers.sort_by_key(|(_, entries, _)| entries.len());
        let mut matched = BTreeSet::new();
        for (i, (_, entries, is_rule)) in layers.iter().enumerate() {
            if i + 1 == layers.len() {
                break;
            }
            for id in entries.keys() {
                if s.stopped() {
                    return;
                }
                if layers[i + 1..]
                    .iter()
                    .any(|(_, other, rule)| (*rule || *is_rule) && other.contains_key(id))
                {
                    matched.insert(*id);
                }
            }
        }
        for id in matched {
            if s.stopped() {
                return;
            }
            let mut origins = layers
                .iter()
                .filter_map(|(label, entries, _)| {
                    let lines = entries.get(&id)?;
                    Some(format!("{label} line {}", lines.join(", ")))
                })
                .collect::<Vec<_>>();
            origins.sort();
            self.found.entry((origins, id)).or_default().push(group);
        }
    }

    fn lines(self, s: &Settings) -> Vec<String> {
        let mut lines = Vec::new();
        // Print each list of consumers once, even for a whole copied file.
        let mut by_scope = BTreeMap::<_, Vec<_>>::new();
        for ((sources, _), groups) in self.found {
            if s.stopped() {
                return Vec::new();
            }
            by_scope
                .entry(groups)
                .or_default()
                .push(sources.join(" and "));
        }
        for (groups, sources) in by_scope {
            let scopes = groups
                .into_iter()
                .flat_map(|group| self.scopes[group].iter().cloned())
                .collect();
            lines.push(format!(
                "Repeated instruction in {} ({}).",
                sources.join(" / "),
                describe(scopes)
            ));
        }
        if !lines.is_empty() {
            lines.push("Compare context and precedence. Repetition alone says nothing about conflicts or whether a safeguard is needed.".into());
        }
        if self.incomplete {
            lines.push(
                "Rule comparison incomplete. Some inputs could not be checked safely.".into(),
            );
        }
        lines
    }
}

pub(crate) fn doctor(s: &Settings, goals: &[&Goal]) -> Vec<String> {
    let mut check = Comparison::default();
    let mut any = false;
    for root in [Some(s.home.as_path()), s.project.dir.as_deref()]
        .into_iter()
        .flatten()
    {
        match input::has_rules(root) {
            Ok(there) => any |= there,
            Err(_) => check.incomplete = true,
        }
    }
    if !any {
        return check.lines(s);
    }
    let mut names = BTreeSet::new();
    for root in roots(s) {
        if input::pipelines(root, &mut names).is_err() {
            check.incomplete = true;
        }
    }
    for (number, name) in names.into_iter().enumerate() {
        if s.stopped() {
            return Vec::new();
        }
        let Some(queue) = pipeline(s, &name) else {
            check.incomplete = true;
            continue;
        };
        let Some(goal) = queue.goals().first() else {
            continue;
        };
        for at in 0..goal.step_count() {
            if s.stopped() {
                return Vec::new();
            }
            let Some(step) = goal.step(at) else {
                continue;
            };
            let step = step.name();
            let scope = if matches!(
                name.as_str(),
                "full-pr" | "quick-pr" | "full-trunk" | "quick-trunk"
            ) && public_step(&step)
            {
                Scope::Shipped(name.clone(), step)
            } else {
                Scope::Pipeline(number + 1, at + 1)
            };
            check.compare(s, goal, at, scope);
        }
    }
    for (i, goal) in goals.iter().enumerate() {
        for at in 0..goal.step_count() {
            if s.stopped() {
                return Vec::new();
            }
            check.compare(s, goal, at, Scope::Saved(i + 1, at + 1, goal.has_steps()));
        }
    }
    check.lines(s)
}

fn prompt_label(name: &str) -> String {
    let label = if name.strip_suffix(".md").is_some_and(public_step) {
        name
    } else {
        "prompt"
    };
    format!("shipped {label}")
}

/// Use exactly the source and selection already read for the displayed request.
#[derive(Default)]
pub(crate) struct Preview {
    check: Comparison,
    layers: Layers,
}

impl Preview {
    pub(super) fn note(
        &mut self,
        s: &Settings,
        layer: Layer,
        path: &Path,
        bytes: &[u8],
        selected: Option<&str>,
    ) {
        let Some(parent) = path.parent() else { return };
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return;
        };
        let rule = layer == Layer::Rules;
        let label = if rule {
            let owner = if parent == s.home.join("rules") {
                "personal"
            } else if s
                .project
                .dir
                .as_ref()
                .is_some_and(|dir| parent == dir.join("rules"))
            {
                "project"
            } else {
                self.check.incomplete = true;
                return;
            };
            let kind = if name == "all.md"
                && !self
                    .layers
                    .iter()
                    .any(|(label, _, _)| label == &format!("{owner} common"))
            {
                "common"
            } else {
                "step"
            };
            format!("{owner} {kind}")
        } else if parent == s.dir.join("prompts") {
            prompt_label(name)
        } else {
            return;
        };
        if parent.parent().is_some_and(Path::is_symlink) || parent.is_symlink() || path.is_symlink()
        {
            self.check.incomplete = true;
            return;
        }
        let Ok(text) = std::str::from_utf8(bytes) else {
            self.check.incomplete = true;
            return;
        };
        let entries = index(s, &mut self.check.words, text, selected, 0);
        self.layers.push((label, Rc::new(entries), rule));
    }

    pub(crate) fn lines(self, s: &Settings, parts: &[Part]) -> Vec<String> {
        let mut check = self.check;
        check.compare_layers(s, Scope::Preview, self.layers);
        let found = !check.found.is_empty();
        let mut notes = check.lines(s);
        if found {
            let sizes = parts
                .iter()
                .filter(|p| p.layer == Layer::Rules)
                .map(|p| p.text.len().to_string())
                .collect::<Vec<_>>();
            notes.push(format!(
                "Local rule bytes in request order: {}.",
                sizes.join(", ")
            ));
        }
        notes
    }
}
