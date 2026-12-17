//! Asking GitHub through its CLI. Whatever goes wrong here can be over in a minute, so each failure ends with "later".

use std::fmt;
use std::ops::Deref;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::answer::End;
use crate::json::Object;
use crate::run;
use crate::world::World;

/// A text that is not empty
#[derive(Debug, Deserialize, PartialEq)]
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
    let (query, at) = (format!("query={query}"), format!("url={url}"));
    let args = [
        "api",
        "graphql",
        "--hostname",
        host(url),
        "-f",
        &query,
        "-f",
        &at,
    ];
    let output = run::output(&world.gh(), &args);
    let output = output.map_err(|error| no_answer(&format!("gh cannot be started: {error}")))?;
    if !output.succeeded() {
        return Err(no_answer(reason(&output.err)));
    }
    // This wants exactly one document.
    let answer = serde_json::from_slice::<Object<Document<T>>>(&output.out);
    let answer = answer.map_err(|_| no_answer(&format!("unexpected answer about {url}")))?;
    Ok(answer.0.data.0.resource.0)
}

fn no_answer(why: &str) -> End {
    End::Later(format!("cannot ask GitHub: {why}"))
}

fn host(url: &str) -> &str {
    let (_, rest) = url.split_once("://").unwrap_or(("", url));
    rest.split('/').next().unwrap_or(rest)
}

/// The last line of an error is the reason. What gh prints from a line with "hint: " on is not part of it.
fn reason(err: &str) -> &str {
    let lines = err.lines().take_while(|line| !line.starts_with("hint: "));
    let last = lines.filter(|line| !line.is_empty()).last();
    last.unwrap_or("no answer")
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
    fn the_reason_is_the_last_line_before_a_hint() {
        assert_eq!(reason("one\ngh: two\n\nhint: three\n    four\n"), "gh: two");
        assert_eq!(reason("hint: three\nfour\n"), "no answer");
        assert_eq!(reason(""), "no answer");
    }
}
