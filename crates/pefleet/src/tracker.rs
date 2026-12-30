//! Asking the tracker about issues. The program in `PEFLEET_TRACKER` knows one tracker and reports facts. What they mean
//! is up to the kernel.

use std::path::PathBuf;
use std::time::Duration;

use pefleet_kernel::issues::{Issue, Looked};
use serde_json::{Value, json};

use crate::drivers::program::End;
use crate::engine::Failure;
use crate::settings::Settings;
use crate::{extension, stop};

/// A person waits for the answer.
const LIMIT: Duration = Duration::from_secs(20);

/// The issue at an address that a person has given
pub fn find(settings: &Settings, url: &str) -> Result<Issue, Failure> {
    let answer = ask(settings, "find", &json!({"url": url}))?;
    let issue = serde_json::from_value(answer);
    let issue: Issue = issue.map_err(|why| broken(settings, "find", &why))?;
    sound(settings, &issue)?;
    Ok(issue)
}

/// The usual listing and, on request, additional issues by the given authors.
pub fn look(
    settings: &Settings,
    items: &[&str],
    authors: &[String],
) -> Result<(Looked, Vec<Issue>), Failure> {
    let mut question = json!({"items": items, "accepted": true});
    if !authors.is_empty() {
        question["authors"] = json!(authors);
    }
    let mut answer = ask(settings, "look", &question)?;
    // An older tracker can ignore the question. Only an explicit array says it searched.
    let authored: Vec<Issue> = if authors.is_empty() {
        vec![]
    } else {
        let extra = answer.get_mut("authored").ok_or_else(|| {
            Failure::Told(format!(
                "{} did not return authored. It may not support searching by author",
                settings.tracker
            ))
        })?;
        serde_json::from_value(extra.take()).map_err(|why| broken(settings, "look", &why))?
    };
    let looked: Looked =
        serde_json::from_value(answer).map_err(|why| broken(settings, "look", &why))?;
    for issue in looked.issues.iter().chain(&authored) {
        sound(settings, issue)?;
    }
    Ok((looked, authored))
}

/// The program, or why it cannot run
pub fn program(settings: &Settings) -> Result<PathBuf, String> {
    extension::named(settings, "PEFLEET_TRACKER", &settings.tracker)
}

/// An answer that is not complete counts as none.
fn broken(settings: &Settings, what: &str, why: &serde_json::Error) -> Failure {
    let name = &settings.tracker;
    let why = format!("{name} is broken: its answer to {what} is not what it has to be: {why}");
    Failure::Told(why)
}

/// Run the program once.
fn ask(settings: &Settings, what: &str, question: &Value) -> Result<Value, Failure> {
    let path = program(settings)?;
    let said = extension::ask_once(settings, &path, what, &question.to_string(), LIMIT)?;
    match said.end {
        End::Exited(0) => {
            serde_json::from_slice(&said.out).map_err(|why| broken(settings, what, &why))
        }
        End::Exited(30) => told(format!(
            "the tracker cannot be asked now. Try again later: {}",
            said.err
        )),
        End::TimedOut => told(format!(
            "the tracker has not answered within {} seconds. Try again later",
            LIMIT.as_secs()
        )),
        End::Stopped => Err(Failure::Exit(stop::exit_code())),
        other => told(format!(
            "{} has no answer (exit code {}): {}",
            said.name,
            other.code(),
            said.err
        )),
    }
}

/// The name goes into the queue, and the address to a worker and to people who copy it. So neither may be empty, and the
/// address may have nothing in it that an address does not have.
fn sound(settings: &Settings, issue: &Issue) -> Result<(), Failure> {
    let url = &issue.url;
    let is_address = ["https://", "http://"].iter().any(|s| url.starts_with(s))
        && url.chars().all(|c| c.is_ascii_graphic());
    if issue.item.is_empty() || !is_address {
        let name = &settings.tracker;
        return told(format!(
            "{name} is broken: an issue has no item, or its url is no address: {url:?}"
        ));
    }
    Ok(())
}

fn told<T>(why: String) -> Result<T, Failure> {
    Err(Failure::Told(why))
}

/// Opaque IDs supplied by the owner. No local policy or pipeline is sent to the tracker.
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Selection {
    pub project: String,
    pub repository: String,
    pub field: String,
    pub option: String,
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub(crate) struct Row {
    pub entry: String,
    pub item: String,
    pub url: String,
    pub state: String,
}

#[derive(serde::Deserialize)]
pub(crate) struct Page {
    #[serde(default)]
    pub preview_only: bool,
    pub rows: Vec<Row>,
    pub next: Value,
    pub field: Option<String>,
    pub option: Option<String>,
}

pub(crate) fn planned(
    settings: &Settings,
    binding: &Selection,
    cursor: &Value,
) -> Result<Page, Failure> {
    let answer = ask(
        settings,
        "planned",
        &json!({"binding":binding,"cursor":cursor}),
    )?;
    let page: Page =
        serde_json::from_value(answer).map_err(|why| broken(settings, "planned", &why))?;
    for row in &page.rows {
        if row.entry.is_empty()
            || (row.state == "issue" && (row.item.is_empty() || row.url.is_empty()))
        {
            return told("incomplete planned row".into());
        }
    }
    Ok(page)
}

/// The row is echoed only after checking membership again. Keep the whole response for comparison
/// if a project check takes time between two reads.
pub(crate) fn current(
    settings: &Settings,
    binding: &Selection,
    row: &Row,
) -> Result<(Issue, Value), Failure> {
    let answer = ask(
        settings,
        "find",
        &json!({"binding":binding,"row":row,"url":row.url}),
    )?;
    let issue: Issue = serde_json::from_value(answer["issue"].clone())
        .map_err(|why| broken(settings, "find", &why))?;
    sound(settings, &issue)?;
    if answer["row"] != json!(row) || issue.item != row.item || issue.url != row.url {
        return told("the issue or its selection changed".into());
    }
    Ok((issue, answer))
}

/// Resolve a URL for display only. A normal find answer also contains these fields.
/// This cannot supply an Issue to any admission path.
pub(crate) fn preview_identity(
    settings: &Settings,
    binding: &Selection,
    url: &str,
) -> Result<(String, String), Failure> {
    let answer = ask(settings, "find", &json!({"url":url,"preview":binding}))?;
    match (answer["item"].as_str(), answer["url"].as_str()) {
        (Some(item), Some(url)) if !item.is_empty() && !url.is_empty() => {
            Ok((item.into(), url.into()))
        }
        _ => told("tracker did not identify the issue".into()),
    }
}

/// Never relay tracker diagnostics or comment text to the terminal.
pub(crate) fn comment(
    settings: &Settings,
    item: &str,
    url: &str,
    link: &str,
) -> Option<pefleet_kernel::issues::Comment> {
    let request = json!({"item":item,"url":url,"comment_url":link}).to_string();
    if request.len() > 8192 {
        return None;
    }
    let path = program(settings).ok()?;
    let said = extension::ask_once(settings, &path, "comment", &request, LIMIT).ok()?;
    if !matches!(said.end, End::Exited(0)) || said.out.len() > 16384 {
        return None;
    }
    serde_json::from_slice(&said.out).ok()
}
