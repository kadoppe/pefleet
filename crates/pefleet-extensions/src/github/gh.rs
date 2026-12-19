//! Asking GitHub through its CLI. Whatever goes wrong here can be over in a minute, so each failure ends with "later".

use std::ffi::OsStr;
use std::fmt;
use std::ops::Deref;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::answer::End;
use crate::json::Object;
use crate::run;
use crate::world::World;

/// A text that is not empty
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(try_from = "String")]
pub struct Word(String);

impl TryFrom<String> for Word {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        if text.is_empty() {
            return Err("an empty text");
        }
        Ok(Word(text))
    }
}

impl Deref for Word {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Word {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The state of a pull request. There are no others.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "UPPERCASE")]
pub enum State {
    Open,
    Closed,
    Merged,
}

#[derive(Deserialize)]
#[serde(bound = "T: DeserializeOwned")]
struct Document<T> {
    data: Object<Data<T>>,
}

#[derive(Deserialize)]
#[serde(bound = "T: DeserializeOwned")]
struct Data<T> {
    resource: Object<T>,
}

/// Ask a GraphQL query about what is at this URL, which the query finds with `resource(url: $url)`. An answer that does not
/// fit the type is no answer.
pub fn ask<T: DeserializeOwned>(world: &World, url: &str, query: &str) -> Result<T, End> {
    let answer: Document<T> = one(&graphql(world, url, query, &[])?, url)?;
    Ok(answer.data.0.resource.0)
}

/// The same for a query that has a list with `$endCursor` and `pageInfo`. This gives every page, and there is at least one.
pub fn pages<T: DeserializeOwned>(world: &World, url: &str, query: &str) -> Result<Vec<T>, End> {
    let out = graphql(world, url, query, &["--paginate"])?;
    // gh prints one document behind the other.
    let pages = serde_json::Deserializer::from_slice(&out).into_iter::<Object<Document<T>>>();
    let pages = pages.map(|page| Ok(page?.0.data.0.resource.0));
    let pages: serde_json::Result<Vec<T>> = pages.collect();
    let pages = pages.ok().filter(|pages| !pages.is_empty());
    pages.ok_or_else(|| unexpected(url))
}

/// What gh prints for a query about what is at this URL, as it is. With anything else than success, this is over until later.
pub fn graphql_call(world: &World, url: &str, query: &str) -> Result<Vec<u8>, End> {
    graphql(world, url, query, &[])
}

fn graphql(world: &World, url: &str, query: &str, options: &[&str]) -> Result<Vec<u8>, End> {
    let (query, at) = (format!("query={query}"), format!("url={url}"));
    let host = ["api", "graphql", "--hostname", host(url)];
    call(
        world,
        &[&host, options, &["-f", &query, "-f", &at]].concat(),
    )
}

/// What gh says to a GraphQL query or mutation with these variables, also if it has failed: gh fails too if only a part of
/// the answer is missing. The host is that of the URL. If gh cannot be started, that is what it has said.
pub fn graphql_output(
    world: &World,
    url: &str,
    query: &str,
    fields: &[(&str, &str)],
) -> run::Output {
    let mut args = ["api", "graphql", "--hostname", host(url), "-f"]
        .map(String::from)
        .to_vec();
    args.push(format!("query={query}"));
    for (name, value) in fields {
        args.extend(["-f".to_string(), format!("{name}={value}")]);
    }
    let output = run::output_of(&world.gh(), &args, &[], b"");
    output.unwrap_or_else(|error| run::Output {
        code: None,
        out: vec![],
        err: format!("gh cannot be started: {error}"),
        has_read_all: true,
    })
}

/// What gh says to a call of the REST API of the host of this URL, with this method (GET without one) and these fields, also
/// if it has failed. If gh cannot be started, that is what it has said.
pub fn rest_output(
    world: &World,
    url: &str,
    method: Option<&str>,
    path: &str,
    fields: &[(&str, &str)],
) -> run::Output {
    let mut args = ["api", "--hostname", host(url)].map(String::from).to_vec();
    if let Some(method) = method {
        args.extend(["--method".to_string(), method.to_string()]);
    }
    args.push(path.to_string());
    for (name, value) in fields {
        args.extend(["-f".to_string(), format!("{name}={value}")]);
    }
    let output = run::output_of(&world.gh(), &args, &[], b"");
    output.unwrap_or_else(|error| run::Output {
        code: None,
        out: vec![],
        err: format!("gh cannot be started: {error}"),
        has_read_all: true,
    })
}

/// The status of an answer of the REST API, as gh writes it at the end of its reason: `gh: Not Found (HTTP 404)`
pub fn http_status(reason: &str) -> Option<u16> {
    let status = reason.strip_suffix(')')?.rsplit_once("(HTTP ")?.1;
    let is_status = status.len() == 3 && status.bytes().all(|c| c.is_ascii_digit());
    is_status.then(|| status.parse().ok()).flatten()
}

/// What gh prints if it has done what it should. With anything else, this is over until later.
pub fn call(world: &World, args: &[&str]) -> Result<Vec<u8>, End> {
    let output = run::output(&world.gh(), args);
    let output = output.map_err(|error| no_answer(&format!("gh cannot be started: {error}")))?;
    if !output.succeeded() {
        return Err(no_answer(reason(&output.err)));
    }
    Ok(output.out)
}

/// What gh says to these arguments with this input, also if it has failed. With an account, which is a directory with the
/// settings of gh, it asks with that login. A token in the environment would win over that, so it gets none.
pub fn output(
    world: &World,
    args: &[&str],
    account: &OsStr,
    input: &[u8],
) -> Result<run::Output, End> {
    const TOKENS: &[&str] = &[
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "GH_ENTERPRISE_TOKEN",
        "GITHUB_ENTERPRISE_TOKEN",
    ];
    let (unset, set) = match account.is_empty() {
        true => (&[][..], vec![]),
        false => (TOKENS, vec![("GH_CONFIG_DIR", account.to_owned())]),
    };
    let output = run::output_without(&world.gh(), args, unset, &set, input);
    output.map_err(|error| no_answer(&format!("gh cannot be started: {error}")))
}

/// What gh has printed for a call that ran beside others
pub struct Printed {
    pub out: Vec<u8>,
    /// Why there is no answer, if what it has printed is none
    pub reason: String,
}

/// Calls that run at the same time. What each has printed decides, and not its exit code: gh also fails if only a part of an
/// answer is missing. One that has not ended after about 14 seconds is ended, so that a host that does not answer cannot
/// take the others with it. Followers have 20.
pub fn all_at_once(world: &World, calls: &[Vec<String>]) -> Vec<Printed> {
    let said = run::all_within(&world.gh(), calls, OsStr::new("0.1"), 140);
    let printed = |said: std::io::Result<run::Output>| match said {
        Ok(said) => Printed {
            reason: reason(&said.err).into(),
            out: said.out,
        },
        Err(error) => Printed {
            out: vec![],
            reason: format!("gh cannot be started: {error}"),
        },
    };
    said.into_iter().map(printed).collect()
}

/// Exactly one document, which is an object of this type
pub fn one<T: DeserializeOwned>(out: &[u8], about: &str) -> Result<T, End> {
    let read = serde_json::from_slice::<Object<T>>(out);
    read.map(|one| one.0).map_err(|_| unexpected(about))
}

/// Exactly one document, which is a list of such objects
pub fn list<T: DeserializeOwned>(out: &[u8], about: &str) -> Result<Vec<T>, End> {
    let read = serde_json::from_slice::<Vec<Object<T>>>(out);
    let read = read.map(|all| all.into_iter().map(|one| one.0).collect());
    read.map_err(|_| unexpected(about))
}

pub fn unexpected(about: &str) -> End {
    no_answer(&format!("unexpected answer about {about}"))
}

pub fn no_answer(why: &str) -> End {
    End::Later(format!("cannot ask GitHub: {why}"))
}

fn host(url: &str) -> &str {
    let (_, rest) = url.split_once("://").unwrap_or(("", url));
    rest.split('/').next().unwrap_or(rest)
}

/// The last line of an error is the reason. What gh prints from a line with "hint: " on is not part of it.
pub fn reason(err: &str) -> &str {
    said_why(err).unwrap_or("no answer")
}

/// The same, and nothing if gh has given no reason
pub fn said_why(err: &str) -> Option<&str> {
    let lines = err.lines().take_while(|line| !line.starts_with("hint: "));
    lines.filter(|line| !line.is_empty()).last()
}

/// Submit one JSON document. Do not retry a mutation after an uncertain result.
pub fn receipt_request(world: &World, input: Vec<u8>) -> std::io::Result<run::Output> {
    run::request_within(
        &world.gh(),
        &["api", "graphql", "--hostname", "github.com", "--input", "-"],
        input,
        std::time::Duration::from_secs(30),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_is_in_the_url() {
        assert_eq!(host("https://github.com/a/b/pull/1"), "github.com");
        assert_eq!(
            host("http://git.example.com:8443/a"),
            "git.example.com:8443"
        );
    }

    #[test]
    fn the_status_is_at_the_end_of_the_reason() {
        assert_eq!(http_status("gh: Not Found (HTTP 404)"), Some(404));
        assert_eq!(
            http_status("gh: Unprocessable Entity (HTTP 422)"),
            Some(422)
        );
        for none in [
            "",
            "unexpected EOF",
            "gh: x (HTTP 42)",
            "gh: x (HTTP 4a2)",
            "gh: x (HTTP 404) more",
        ] {
            assert_eq!(http_status(none), None, "{none}");
        }
    }

    #[test]
    fn the_reason_is_the_last_line_before_a_hint() {
        assert_eq!(reason("one\ngh: two\n\nhint: three\n    four\n"), "gh: two");
        assert_eq!(reason("hint: three\nfour\n"), "no answer");
        assert_eq!(reason(""), "no answer");
    }
}
