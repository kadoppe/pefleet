//! Helper: for `github/comments` and `github/answers`, the card about one thread of comments, and what is done after the
//! answer. Only this posts anything, and only what the person has read in the card.
//!
//! The file is `$PEFLEET_HOME/proposals/NAME.json`. Each step is noted there, so a second call does only what is missing. A
//! reply that was posted without an answer from GitHub is found by its last line. Copies of the old script read and write
//! the same files, so each note reads the file again and changes only its own part of it, as the script did with jq.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use super::covers::covers;
use super::{gh, open_comments};
use crate::answer::{Answer, End};
use crate::card;
use crate::jq::{self, get, is_true, raw, same, text};
use crate::state::{self, Lock};
use crate::world::World;

pub const CHANGES: &str =
    "asks a person about comments, answers them on GitHub, and asks for another review";

/// What reads the answers of the cards
const PROGRAM: &str = "github/comments";

const USAGE: &str = "usage: proposal ask|take NAME | settle NAME FILE";

/// What can be done about a card
pub enum Step {
    /// Ask the person, with the card in the file.
    Ask,
    /// Read the answer, and note in the file what it means.
    Take,
    /// Do what needs no worker, or no worker any more: reply, 👀, another review, close the card. This is what
    /// `github/open-comments` has said about the pull request, or `None` if that is not what it says.
    Settle(Option<Value>),
}

/// `github/proposal ask|take NAME`, or `settle NAME FILE`
pub fn run(world: &World) -> Result<Answer, End> {
    let args = world.args();
    let [what, name, rest @ ..] = &args[..] else {
        return Err(End::Broken(USAGE.into()));
    };
    let name = name.to_string_lossy();
    let card = Card::of(world, &name)?;
    let step = match what.to_str() {
        Some("ask") => Step::Ask,
        Some("take") => Step::Take,
        Some("settle") => {
            let live = rest
                .first()
                .and_then(|file| state::document(Path::new(file)));
            Step::Settle(live)
        }
        _ => return Err(End::Broken(USAGE.into())),
    };
    card.step(step).map(|()| Answer::Fine)
}

/// Do a step about the card with this name. A broken file of the card is an error at once.
pub fn step(world: &World, name: &str, step: Step) -> Result<(), End> {
    Card::of(world, name)?.step(step)
}

/// How a step ends early: as the program ends, or with 0 at once
enum Stop {
    End(End),
    Fine,
}

impl From<End> for Stop {
    fn from(end: End) -> Self {
        Stop::End(end)
    }
}

type Done = Result<(), Stop>;

/// A card about a thread of comments, and its file
struct Card<'a> {
    world: &'a World,
    name: String,
    path: PathBuf,
    goal: OsString,
    program: OsString,
    /// The host of GitHub, once it is known
    host: String,
    /// The comments that wait for this, without those that have a 👀 already
    waiting: Vec<Value>,
}

impl<'a> Card<'a> {
    fn of(world: &'a World, name: &str) -> Result<Self, End> {
        let path = state::proposals(world)?.join(format!("{name}.json"));
        let file = state::document(&path).filter(|file| {
            file["card"].is_object()
                && jq::path(file, &["thread", "id"]).is_some_and(Value::is_string)
        });
        if file.is_none() {
            let why = format!("{} is not what github/answers writes", path.display());
            return Err(End::Broken(why));
        }
        let goal = world
            .goal()
            .ok_or_else(|| End::Broken("PEFLEET_GOAL_ID is not set".into()))?;
        Ok(Card {
            world,
            name: name.into(),
            path,
            goal,
            program: world.program()?,
            host: String::new(),
            waiting: vec![],
        })
    }

    fn step(mut self, step: Step) -> Result<(), End> {
        let Some(lock) = Lock::of(&self.path) else {
            return Err(End::Later(format!(
                "somebody else is busy with the card {}",
                self.name
            )));
        };
        let done = match step {
            Step::Ask => self.ask(),
            Step::Take => self.take(),
            Step::Settle(live) => self.settle(live),
        };
        drop(lock);
        match done {
            Ok(()) | Err(Stop::Fine) => Ok(()),
            Err(Stop::End(end)) => Err(end),
        }
    }

    // --- The file ---

    /// The file as it is now, or nothing if it cannot be read any more
    fn file(&self) -> Value {
        state::document(&self.path).unwrap_or_default()
    }

    /// What `jq -r 'PATH // empty'` prints of the file
    fn get(&self, keys: &[&str]) -> String {
        raw(get(&self.file(), keys))
    }

    /// Change the file. `None` from the change is an error of jq, and then nothing is written.
    fn note(&self, change: impl FnOnce(&mut Value) -> Option<()>) -> Done {
        let cannot = || End::Broken(format!("cannot write {}", self.path.display()));
        let mut file = state::document(&self.path).ok_or_else(cannot)?;
        change(&mut file).ok_or_else(cannot)?;
        state::write_document(&self.path, &file)?;
        Ok(())
    }

    // --- Cards ---

    fn card(&self, args: &[&str], input: &[u8]) -> card::Said {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        card::card(&self.program, &args, input)
    }

    /// Write the card that is in the file.
    fn write_card(&self) -> card::Said {
        let text = crate::json::as_jq_writes(&self.file()["card"]);
        let goal = self.goal.to_string_lossy();
        let args = [
            &*self.name,
            "--to",
            PROGRAM,
            "--with",
            &goal,
            "--from",
            &goal,
            "-",
        ];
        self.card(&args, &text)
    }

    /// How the card stands, such as `open` or `answered`
    fn state(&self) -> Result<String, End> {
        let said = self
            .card(&["--state", &self.name], b"")
            .map_err(End::Broken)?;
        let state = crate::json::lossy(&said).map(|said| raw(get(&said, &["state"])));
        state
            .filter(|state| !state.is_empty())
            .ok_or_else(|| End::Broken("pefleet card --state says nothing".into()))
    }

    /// Is the text that the person has answered the one in the file?
    fn is_same(&self, answer: &[u8]) -> bool {
        let answered = serde_json::Deserializer::from_slice(answer)
            .into_iter::<Value>()
            .next();
        let answered = match answered {
            None => Value::Null,
            Some(Ok(answered)) => answered,
            Some(Err(_)) => return false,
        };
        let texts = |card: &Value| -> Option<Value> {
            let keys = [
                "title",
                "about",
                "decide",
                "recommend",
                "unsure",
                "options",
                "yes",
            ];
            let card = jq::at(card, "card")?;
            let texts = keys
                .iter()
                .map(|key| Some((key.to_string(), jq::at(card, key)?.clone())));
            Some(Value::Object(texts.collect::<Option<Map<_, _>>>()?))
        };
        match (texts(&self.file()), texts(&answered)) {
            (Some(mine), Some(theirs)) => same(&mine, &theirs),
            _ => false,
        }
    }

    fn ask(&self) -> Done {
        if let Err(why) = self.write_card() {
            if self.state()? != "answered" {
                return Err(End::Broken(why).into());
            }
            // The person was faster. If that is an answer to this text, a run before this one has ended in the middle.
            let take = ["--take", &*self.name, "--to", PROGRAM];
            let answer = self
                .card(&take, b"")
                .map_err(|_| End::Unanswered(String::new()))?;
            if !self.is_same(&answer) {
                let said = "You had answered the card before this one. That answer was not used.";
                self.note(|file| {
                    let card = file.get_mut("card")?;
                    let about = text(jq::at(card, "about")?);
                    card["about"] = json!(format!("{said}\n\n{about}"));
                    Some(())
                })?;
                self.write_card().map_err(End::Broken)?;
            }
        }
        self.note(|file| {
            file.as_object_mut()?.insert("asked".into(), json!(true));
            Some(())
        })
    }

    /// Close the card with a sentence about what was done, and note that nothing is left to do.
    fn finish(&self, how: &str, say: &str) -> Done {
        if let Err(why) = self.card(&["--close", &self.name, "--say", say], b"") {
            match self.state()?.as_str() {
                // The person has written something new. The next look reads it.
                "answered" => return Err(Stop::Fine),
                "closed" | "none" => {}
                _ => return Err(End::Unanswered(format!("{why}\n")).into()),
            }
        }
        self.note(|file| {
            let mut done = match jq::at(file, "done")? {
                Value::Null | Value::Bool(false) => Map::new(),
                Value::Object(done) => done.clone(),
                _ => return None,
            };
            done.insert("how".into(), json!(how));
            done.insert("at".into(), json!(now()));
            file["done"] = Value::Object(done);
            Some(())
        })
    }

    fn take(&self) -> Done {
        // Taken back a moment ago, or somebody else holds the cards
        let cannot = || End::Later(format!("cannot read the answer to {}", self.name));
        let take = ["--take", &*self.name, "--to", PROGRAM];
        let said = self.card(&take, b"").map_err(|_| cannot())?;
        let answer = crate::json::lossy(&said)
            .filter(|answer| answer["fit"].is_string() && answer["at"].is_number())
            .ok_or_else(cannot)?;
        if !self.is_same(&said) {
            self.finish(
                "differs",
                "Nothing was posted: the card was not the one that was proposed.",
            )?;
            let why = format!(
                "The card {} was not the one that was proposed. Nothing was posted",
                self.name
            );
            return Err(End::Person(why.into_bytes()).into());
        }
        // A new answer begins anew. What was pushed stays.
        self.note(|file| {
            if same(jq::path(file, &["decided", "at"])?, &answer["at"]) {
                return Some(());
            }
            let action = match answer["answer"].as_str() {
                Some("option") => {
                    let option = answer["option"].as_f64()?;
                    let actions = jq::at(file, "actions")?;
                    index(actions, option - 1.0)?.clone()
                }
                Some("text") => {
                    let said = answer["text"].as_str()?;
                    match is_own_reply(said) {
                        true => json!("own"),
                        false => json!("text"),
                    }
                }
                _ => Value::Null,
            };
            if action.is_null() {
                return None;
            }
            let earlier = match file["decided"].clone() {
                Value::Null | Value::Bool(false) => Value::Null,
                Value::Object(mut earlier) => {
                    earlier.remove("earlier");
                    Value::Object(earlier)
                }
                _ => return None,
            };
            let text = match &answer["text"] {
                Value::Null | Value::Bool(false) => json!(""),
                said => said.clone(),
            };
            let decided = json!({"answer": answer["answer"], "option": answer["option"], "action": action, "text": text,
                "at": answer["at"], "earlier": earlier});
            let file = file.as_object_mut()?;
            file.insert("decided".into(), decided);
            file.insert("carried".into(), Value::Null);
            file.insert("done".into(), Value::Null);
            Some(())
        })
    }

    // --- GitHub ---

    /// Send a mutation. `true`: done, `false`: GitHub has refused, and will again. What it has said comes with it.
    fn change(&self, query: &str, variables: Value) -> Result<(bool, Vec<u8>), Stop> {
        // Texts go through the input and not through the arguments, which other users can see.
        let question = crate::json::as_jq_writes(&json!({"query": query, "variables": variables}));
        let args = [
            "api",
            "graphql",
            "--hostname",
            &self.host,
            "-H",
            "X-Github-Next-Global-ID: 1",
            "--input",
            "-",
        ];
        let said = gh::output(self.world, &args, OsStr::new(""), &question)?;
        if said.succeeded() {
            return Ok((true, said.out));
        }
        // Without a reason, nobody knows whether it was done.
        let refused =
            one_document(&said.out).is_some_and(|answer| match jq::at(&answer, "errors") {
                Some(Value::Array(errors)) if !errors.is_empty() => errors.iter().all(|error| {
                    let kind = jq::at(error, "type");
                    kind.is_some_and(|kind| {
                        kind.as_str().is_some_and(|kind| kind != "RATE_LIMITED")
                    })
                }),
                _ => false,
            });
        if !refused {
            return Err(gh::no_answer(gh::reason(&said.err)).into());
        }
        Ok((false, said.out))
    }

    fn reply(&self) -> Done {
        // What the person was there for themselves needs no reply any more.
        if self.waiting.is_empty() {
            return Ok(());
        }
        let file = self.file();
        let Some(body) = reply_to(&file)
            .ok_or_else(|| End::Broken(format!("cannot read {}", self.path.display())))?
        else {
            return Ok(());
        };
        let kind = self.get(&["thread", "kind"]);
        let subject = match kind.as_str() {
            "thread" => self.get(&["thread", "id"]),
            _ => self.get(&["pr", "id"]),
        };
        let variables = json!({"subject": subject, "body": body});
        let mutation = match kind.as_str() {
            "thread" => {
                "mutation reply($subject: ID!, $body: String!) { addPullRequestReviewThreadReply(input: {pullRequestReviewThreadId: $subject, body: $body}) { comment { url state } } }"
            }
            _ => {
                "mutation talk($subject: ID!, $body: String!) { addComment(input: {subjectId: $subject, body: $body}) { commentEdge { node { url } } } }"
            }
        };
        let (done, answer) = self.change(mutation, variables)?;
        if !done {
            let made = self.get(&["made"]);
            let made = match made.is_empty() {
                true => String::new(),
                false => format!(" The change is in {}.", jq::first(&made, 8)),
            };
            let url = self.get(&["thread", "url"]);
            self.finish(
                "refused",
                &format!("Nothing was posted: GitHub refused the reply to {url}.{made}"),
            )?;
            let number = self.get(&["pr", "number"]);
            let why = format!("GitHub refused a reply on #{number}. Answer there yourself");
            return Err(End::Person(why.into_bytes()).into());
        }
        let answer = one_document(&answer).unwrap_or_default();
        // `//` of jq takes an error on its left for nothing.
        let at = (|| {
            let data = jq::at(&answer, "data")?;
            let comment = jq::path(data, &["addPullRequestReviewThreadReply", "comment"]);
            let posted = match comment.filter(|comment| is_true(comment)) {
                Some(comment) => comment,
                None => jq::path(data, &["addComment", "commentEdge", "node"])?,
            };
            Some(raw(jq::at(posted, "url").unwrap_or(&Value::Null)))
        })();
        let at = at.unwrap_or_default();
        if at.is_empty() {
            return Err(gh::no_answer("unexpected answer to a reply").into());
        }
        let state = jq::path(
            &answer,
            &[
                "data",
                "addPullRequestReviewThreadReply",
                "comment",
                "state",
            ],
        );
        let hidden = state.is_some_and(|state| state == "PENDING");
        self.note(|file| {
            let done = done_of(file)?;
            done.insert("reply".into(), json!(at));
            if hidden {
                done.insert("hidden".into(), json!(true));
            }
            Some(())
        })
    }

    /// React to each comment that the person has decided about, and to no other.
    fn see(&self) -> Done {
        let seen = |seen: bool| {
            move |file: &mut Value| {
                done_of(file)?.insert("seen".into(), json!(seen));
                Some(())
            }
        };
        if self.waiting.is_empty() {
            return self.note(seen(true));
        }
        let keys: Vec<String> = (0..self.waiting.len()).map(|n| format!("c{n}")).collect();
        let variables: Map<String, Value> = keys
            .iter()
            .cloned()
            .zip(self.waiting.iter().cloned())
            .collect();
        let names: Vec<String> = keys.iter().map(|key| format!("${key}: ID!")).collect();
        let reactions = keys.iter().map(|key| {
            format!("{key}: addReaction(input: {{subjectId: ${key}, content: EYES}}) {{ clientMutationId }}")
        });
        let reactions: Vec<String> = reactions.collect();
        let query = format!(
            "mutation react({}) {{ {} }}",
            names.join(", "),
            reactions.join(" ")
        );
        let (done, _) = self.change(&query, Value::Object(variables))?;
        self.note(seen(done))
    }

    /// Ask those for another review whose comments have led to a change, and who have nothing open any more.
    fn again(&self) -> Done {
        if !did(&self.file()) || !self.get(&["done", "asked"]).is_empty() {
            return Ok(());
        }
        let url = self.get(&["pr", "url"]);
        // Whatever has kept it from an answer, the next look asks again.
        let live = match open_comments::read(&comments_world(), &url) {
            Ok(live) => live,
            Err(End::Person(text)) => {
                return Err(End::Later(String::from_utf8_lossy(&text).into()).into());
            }
            Err(End::Later(text)) => return Err(End::Later(text).into()),
            Err(End::Broken(why) | End::Unanswered(why)) => {
                crate::answer::tell(&why);
                return Err(End::Later(String::new()).into());
            }
            Err(End::No) => return Err(End::Later(String::new()).into()),
        };
        let file = self.file();
        let mut ids = Vec::new();
        for (id, commit) in to_ask_again(&live, &file).unwrap_or_default() {
            if id.is_empty() {
                continue;
            }
            if !commit.is_empty() && covers(&commit, &text(&live["head"]), &text(&live["base"])) {
                continue;
            }
            ids.push(id);
        }
        if ids.is_empty() {
            return self.note(|file| {
                done_of(file)?.insert("asked".into(), json!("nobody"));
                Some(())
            });
        }
        let variables = json!({"pr": self.get(&["pr", "id"]), "ids": ids});
        let mutation = "mutation again($pr: ID!, $ids: [ID!]!) { requestReviews(input: {pullRequestId: $pr, userIds: $ids, union: true}) { clientMutationId } }";
        let (done, _) = self.change(mutation, variables)?;
        self.note(|file| {
            let asked = match done {
                true => {
                    let people = jq::each(jq::at(file, "people")?)?;
                    let mut logins = Vec::new();
                    for one in people {
                        let id = jq::at(one, "id")?;
                        if ids.iter().any(|asked| id == asked) {
                            logins.push(match jq::at(one, "login")? {
                                Value::Null => String::new(),
                                login => text(login),
                            });
                        }
                    }
                    logins.join(", ")
                }
                false => "refused".into(),
            };
            done_of(file)?.insert("asked".into(), json!(asked));
            Some(())
        })
    }

    fn settle(&mut self, live: Option<Value>) -> Done {
        let live = live.filter(|live| live["threads"].is_array());
        let live = live.ok_or_else(|| End::Broken("usage: proposal settle NAME FILE".into()))?;
        let number = self.get(&["pr", "number"]);
        if !self.get(&["done", "how"]).is_empty() {
            return Err(Stop::Fine);
        }
        let before = self.get(&["decided", "at"]);
        self.take()?;
        if before.is_empty() || before != self.get(&["decided", "at"]) {
            return Err(Stop::Fine);
        }
        let action = self.get(&["decided", "action"]);
        if !["answer", "leave", "post", "nothing", "own"].contains(&action.as_str())
            && self.get(&["carried"]).is_empty()
        {
            return Err(Stop::Fine);
        }
        let file = self.file();
        let broken = || {
            End::Broken(format!(
                "{} and the comments do not fit",
                self.path.display()
            ))
        };
        let id = jq::path(&file, &["thread", "id"])
            .ok_or_else(broken)?
            .clone();
        // The reply can be there without an answer from GitHub. The next card has to know that too.
        let decided = jq::path(&file, &["decided", "at"])
            .ok_or_else(broken)?
            .clone();
        let markers = jq::each(get(&live, &["markers"])).ok_or_else(broken)?;
        let mut marker = None;
        for one in markers {
            if same(jq::at(one, "thread").ok_or_else(broken)?, &id)
                && same(jq::at(one, "decided").ok_or_else(broken)?, &decided)
            {
                marker = Some(one);
                break;
            }
        }
        let marker = match marker {
            Some(marker) => raw(jq::at(marker, "url").ok_or_else(broken)?),
            None => String::new(),
        };
        if !marker.is_empty() && self.get(&["done", "reply"]).is_empty() {
            self.note(|file| {
                done_of(file)?.insert("reply".into(), json!(marker));
                Some(())
            })?;
        }
        // Somebody has written again or changed a text, so the decision was about something else.
        let threads = jq::each(&live["threads"]).ok_or_else(broken)?;
        let mut mine = Vec::new();
        let mut versions = Vec::new();
        for thread in threads {
            if same(jq::at(thread, "id").ok_or_else(broken)?, &id) {
                mine.push(thread);
                versions.extend(
                    jq::each(jq::at(thread, "version").ok_or_else(broken)?)
                        .ok_or_else(broken)?
                        .into_iter()
                        .cloned(),
                );
            }
        }
        let file = self.file();
        let newer = jq::without(
            &Value::Array(versions),
            jq::at(&file, "version").ok_or_else(broken)?,
        );
        if !newer.ok_or_else(broken)?.is_empty() {
            return Err(Stop::Fine);
        }
        if is_true(&live["draft_review"]) {
            let why = format!(
                "You have a review on #{number} that is not submitted. Submit or delete it, and the replies are posted after that"
            );
            return Err(End::Person(why.into_bytes()).into());
        }
        let url = self.get(&["pr", "url"]);
        let host = url.split_once("://").map_or(&*url, |(_, rest)| rest);
        self.host = host.split('/').next().unwrap_or_default().into();
        let gone = mine.is_empty();
        let mut waiting = Vec::new();
        for thread in mine {
            for comment in
                jq::each(jq::at(thread, "comments").ok_or_else(broken)?).ok_or_else(broken)?
            {
                if is_true(jq::at(comment, "counts").ok_or_else(broken)?) {
                    waiting.push(jq::at(comment, "id").ok_or_else(broken)?.clone());
                }
            }
        }
        self.waiting = waiting;
        self.note(|file| {
            done_of(file)?;
            Some(())
        })?;
        if self.get(&["done", "reply"]).is_empty() {
            self.reply()?;
        }
        if self.get(&["done", "seen"]).is_empty() {
            self.see()?;
        }
        self.again()?;
        let said =
            what_was_done(&self.file(), gone, !self.waiting.is_empty()).ok_or_else(broken)?;
        self.finish("answered", &said)
    }
}

/// The world of `github/open-comments`, which this asks about the comments
fn comments_world() -> World {
    World {
        needs: &["gh"],
        changes: None,
        settings: open_comments::SETTINGS,
    }
}

/// Seconds since 1970, as `now | floor` of jq
pub fn now() -> i64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(now.as_secs()).unwrap_or(i64::MAX)
}

/// Exactly one document, as `jq -s 'length == 1'` wants it
fn one_document(text: &[u8]) -> Option<Value> {
    crate::json::lossy(text)
}

/// `.[n]` of jq, which counts from the end for a negative number. A fraction is cut off.
fn index(list: &Value, n: f64) -> Option<&Value> {
    let Value::Array(list) = list else {
        return list.is_null().then_some(&Value::Null);
    };
    let n = n.floor() as i64;
    let n = if n < 0 { n + list.len() as i64 } else { n };
    Some(
        usize::try_from(n)
            .ok()
            .and_then(|n| list.get(n))
            .unwrap_or(&Value::Null),
    )
}

/// `.done`, made an object first if it is nothing. `None` if it is something else.
fn done_of(file: &mut Value) -> Option<&mut Map<String, Value>> {
    let file = file.as_object_mut()?;
    let done = file.entry("done").or_insert(Value::Null);
    if !is_true(done) {
        *done = json!({});
    }
    done.as_object_mut()
}

/// What follows the word `reply:` at the beginning of a text of the person, and the blanks behind it, if it begins so
fn after_reply(said: &str) -> Option<&str> {
    let rest = said.trim_start_matches(jq::is_blank);
    let word = rest.get(..6)?;
    word.eq_ignore_ascii_case("reply:")
        .then(|| rest[6..].trim_start_matches(jq::is_blank))
}

/// Is a text that the person has written their own reply? It begins with `reply:` and has more.
pub fn is_own_reply(said: &str) -> bool {
    after_reply(said).is_some_and(|rest| !rest.is_empty())
}

/// The reply of the person without the word `reply:` and the blanks at either end
fn own_reply(said: &str) -> String {
    let rest = after_reply(said).unwrap_or(said);
    rest.trim_end_matches(jq::is_blank).into()
}

/// Is the commit in the file what this decision was about? One can be left from a decision whose reply was never posted.
fn did(file: &Value) -> bool {
    let action = get(file, &["decided", "action"]);
    !get(file, &["made"]).is_null()
        && (get(file, &["kind"]) == "reply" || action == "change" || action == "text")
}

/// What is posted about the decision in the file, if anything. `None` if the file cannot say it.
fn reply_to(file: &Value) -> Option<Option<String>> {
    let action = jq::path(file, &["decided", "action"])?;
    let made = match did(file) {
        true => jq::at(file, "made")?.clone(),
        false => Value::Null,
    };
    let said = match action.as_str() {
        Some("change") if is_true(&made) => {
            jq::path(file, &["proposal", "replies", "change"])?.clone()
        }
        Some("answer") => jq::path(file, &["proposal", "replies", "answer"])?.clone(),
        Some("post") => jq::at(file, "reply")?.clone(),
        Some("own") => json!(own_reply(jq::path(file, &["decided", "text"])?.as_str()?)),
        _ => Value::Null,
    };
    if said.is_null() {
        return Some(None);
    }
    let said = said.as_str()?;
    let url = text(jq::path(file, &["thread", "url"])?);
    let own = action == "own";
    let before = match (jq::path(file, &["thread", "kind"])? == "thread", own) {
        (true, true) => String::new(),
        (true, false) => "Answered by an agent:\n\n".into(),
        (false, true) => format!("To {url}:\n\n"),
        (false, false) => format!("Answered by an agent, to {url}:\n\n"),
    };
    let changed = match is_true(&made) && !own {
        true => format!(
            "\n\nChanged in {}{}.",
            jq::first(made.as_str()?, 8),
            made_in(file)?
        ),
        false => String::new(),
    };
    let id = text(jq::path(file, &["thread", "id"])?);
    let at = text(jq::path(file, &["decided", "at"])?);
    Some(Some(format!(
        "{before}{said}{changed}\n\n<!-- pefleet:answer {id} {at} -->"
    )))
}

/// Where the change is, if not on the pull request of the thread
fn made_in(file: &Value) -> Option<String> {
    let made_in = jq::at(file, "made_in")?;
    Some(match is_true(made_in) {
        true => format!(", in #{}", text(made_in)),
        false => String::new(),
    })
}

/// The reviewers who are asked again, with the commit that they have approved, if they have. `None` is an error of jq.
fn to_ask_again(live: &Value, file: &Value) -> Option<Vec<(String, String)>> {
    let people = jq::each(jq::at(file, "people")?)?;
    let requested = jq::each(jq::at(live, "requested")?)?;
    let mut asked = Vec::new();
    for reviewer in jq::each(jq::at(live, "reviewers")?)? {
        let id = jq::at(reviewer, "id")?;
        let is_bot = is_true(jq::at(reviewer, "is_bot")?);
        if is_bot || same(id, jq::at(live, "author")?) || same(id, jq::at(live, "me")?) {
            continue;
        }
        let mut is_listed = false;
        for one in &people {
            is_listed |= same(jq::at(one, "id")?, id);
        }
        if !is_listed || jq::is_in(id, &requested) {
            continue;
        }
        let mut has_open = false;
        for thread in jq::each(jq::at(live, "threads")?)? {
            if !is_true(jq::at(thread, "open")?) {
                continue;
            }
            for comment in jq::each(jq::at(thread, "comments")?)? {
                has_open |=
                    is_true(jq::at(comment, "counts")?) && same(jq::at(comment, "node")?, id);
            }
        }
        if has_open {
            continue;
        }
        let opinion = jq::at(reviewer, "opinion")?;
        let commit = match jq::at(opinion, "state")? == "APPROVED" {
            true => tsv(jq::at(opinion, "commit")?),
            false => String::new(),
        };
        asked.push((tsv(id), commit));
    }
    Some(asked)
}

/// A value as `@tsv` of jq writes it, for what can be in an ID
fn tsv(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        other => text(other),
    }
}

/// The sentence with which the card is closed. `None` is an error of jq.
fn what_was_done(file: &Value, gone: bool, waited: bool) -> Option<String> {
    let made = jq::at(file, "made")?;
    let changed = match (did(file), is_true(made)) {
        (false, true) => format!(
            "The change in {} from before is still there.",
            jq::first(made.as_str()?, 8)
        ),
        (true, true) => format!(
            "Changed in {}{}.",
            jq::first(made.as_str()?, 8),
            made_in(file)?
        ),
        (_, false) => "Changed nothing.".into(),
    };
    let done = jq::at(file, "done")?;
    let reply = jq::at(done, "reply")?;
    let posted = if is_true(reply) {
        let hidden = match is_true(jq::at(done, "hidden")?) {
            true => " It is in a review of yours that you have not submitted.",
            false => "",
        };
        format!("Posted the reply: {}{hidden}", text(reply))
    } else if gone {
        "Posted nothing, because the comment is gone.".into()
    } else if waited {
        "Posted nothing.".into()
    } else {
        "Posted nothing, because the comments had your 👀 already.".into()
    };
    let mut said = vec![changed, posted];
    if jq::at(done, "seen")? == &json!(false) {
        said.push("GitHub did not take the 👀.".into());
    }
    let asked = match jq::at(done, "asked")? {
        Value::Null | Value::Bool(false) => json!("nobody"),
        asked => asked.clone(),
    };
    match asked.as_str() {
        Some("nobody") => {}
        Some("refused") => said.push("GitHub did not let me ask for another review.".into()),
        _ => said.push(format!("Asked {} for another review.", text(&asked))),
    }
    Some(jq::first(&said.join(" "), 500))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_of_the_person_begins_with_its_word() {
        for (said, is_own, reply) in [
            (" Reply: No.\nNever.\n ", true, "No.\nNever."),
            ("reply:x", true, "x"),
            ("REPLY:\u{3000}y", true, "y"),
            ("reply:", false, ""),
            ("reply: \n", false, ""),
            ("Please reply: no", false, "Please reply: no"),
            ("replyx", false, "replyx"),
            ("ü", false, "ü"),
        ] {
            assert_eq!(is_own_reply(said), is_own, "{said:?}");
            if is_own {
                assert_eq!(own_reply(said), reply, "{said:?}");
            }
        }
    }

    #[test]
    fn an_option_is_counted_as_jq_counts() {
        let actions = json!(["a", "b"]);
        assert_eq!(index(&actions, 0.0), Some(&json!("a")));
        assert_eq!(index(&actions, -1.0), Some(&json!("b")));
        assert_eq!(index(&actions, 2.0), Some(&Value::Null));
        assert_eq!(index(&json!("x"), 0.0), None);
    }

    #[test]
    fn the_reply_names_the_commit_and_the_decision() {
        let file = json!({"kind": "proposal", "made": "0123456789abcdef", "made_in": 12,
            "thread": {"id": "T1", "kind": "thread", "url": "U"},
            "decided": {"action": "change", "at": 7}, "proposal": {"replies": {"change": "Renamed."}}});
        assert_eq!(
            reply_to(&file),
            Some(Some("Answered by an agent:\n\nRenamed.\n\nChanged in 01234567, in #12.\n\n<!-- pefleet:answer T1 7 -->".into()))
        );
        let mut own = file.clone();
        own["decided"] = json!({"action": "own", "at": 8, "text": "reply: Hi"});
        own["thread"]["kind"] = json!("review");
        assert_eq!(
            reply_to(&own),
            Some(Some("To U:\n\nHi\n\n<!-- pefleet:answer T1 8 -->".into()))
        );
        own["decided"]["action"] = json!("leave");
        assert_eq!(reply_to(&own), Some(None));
    }
}
