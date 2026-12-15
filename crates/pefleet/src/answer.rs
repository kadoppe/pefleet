//! What an answer of the person in `inbox` does. It goes into the card, where an agent finds it. The view only says which
//! key was pressed, and everything that can be in the way is looked at here, at that moment.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use pefleet_kernel::cards::{Answer, Card, Kind};
use serde_json::Value;

use crate::cards::{Cards, id};
use crate::drivers::program::Program;
use crate::engine::now;
use crate::inbox::given;
use crate::scratch::Scratch;

/// How long the view stands still for somebody else who changes the cards
const PATIENCE: Duration = Duration::from_secs(1);
/// What is below this line in the file for the editor is only for reading.
const END: &str = "------ >8 ------";

/// What the person has answered
pub enum Say<'a> {
    Yes,
    No,
    /// From 1 on
    Option(usize),
    Text(&'a str),
    /// Take the last answer back.
    Back,
}

/// Put an answer into the card of this entry, as it was on the screen. Returns it as the view has it, or why nothing has
/// changed, for the person.
pub fn give(cards: &Cards, entry: &Value, say: Say, via: &str) -> Result<Value, String> {
    let shown: Card = serde_json::from_value(entry["card"].clone())
        .map_err(|_| "There is no card that can be answered.".to_string())?;
    // What was answered since then is not in the `id`.
    let is_as_shown = |card: &Card| card.answers == shown.answers;
    let begun = Instant::now();
    let locked = cards.lock(|| begun.elapsed() > PATIENCE);
    let locked = locked.map_err(|why| match begun.elapsed() > PATIENCE {
        true => "Nothing was answered: somebody is changing the cards. Try again.".into(),
        false => why,
    })?;
    let Some(mut card) = locked.same(&shown) else {
        return Err("It is not open any more.".into());
    };
    if id(&card) != id(&shown) {
        return Err("The card has changed. Read it, and answer again.".into());
    }
    let (answer, option, text) = match say {
        Say::Back => {
            let at = |card: &Card| card.answers.last().map(|last| last.at);
            if at(&card) != at(&shown) {
                return Err("There is another answer now. Look at that first.".into());
            }
            if card.waiting_answer().is_none() {
                return Err(match card.answers.is_empty() {
                    true => "There is nothing to take back.".into(),
                    false => "Too late: somebody has read it already.".into(),
                });
            }
            card.answers.pop();
            locked.write(&card)?;
            return Ok(Value::Null);
        }
        Say::Yes => (Kind::Yes, None, ""),
        Say::No => (Kind::No, None, ""),
        Say::Option(number) => {
            let options = &card.text.options;
            let option = number.checked_sub(1).and_then(|at| options.get(at));
            let text = option.map(String::as_str).unwrap_or_default();
            (Kind::Option, Some(number), text)
        }
        Say::Text(text) => (Kind::Text, None, text),
    };
    // No two answers of a card have the same time, because that tells them apart.
    let last = card.answers.last().map_or(0, |last| last.at);
    let answer = Answer {
        answer,
        option,
        text: text.trim().into(),
        at: now().max(last + 1),
        via: via.into(),
        taken_at: None,
        taken_by: None,
        rest: Default::default(),
    };
    card.may_answer(&answer)?;
    // Somebody has read an answer that this person has not seen, or their own one. They could say the opposite of it, or
    // the same for a second time.
    if !is_as_shown(&card) {
        return Err("Somebody has read an answer in the meantime. Look at that first.".into());
    }
    let given = given(&answer);
    card.answers.push(answer);
    locked.write(&card)?;
    Ok(given)
}

/// Let the person go on with their text in an editor, with the card below it. `editor` is a command as the shell takes it,
/// like that of git. The terminal has to be free for it.
pub fn edit(editor: &str, entry: &Value, text: &str) -> Result<String, String> {
    let scratch = Scratch::new("answer")?;
    let file = scratch.path().join("answer.md");
    let card = &entry["card"];
    let part = |key: &str| card[key].as_str().unwrap_or_default().trim();
    let below = ["title", "about", "decide", "recommend", "unsure"].map(part);
    let below = below.join("\n\n");
    let whole = format!(
        "{text}\n\n{END}\nOnly what is above that line is your answer. Nothing is sent yet when you leave the editor.\n\n{below}\n"
    );
    fs::write(&file, whole).map_err(|error| format!("cannot write {}: {error}", file.display()))?;
    run(editor, &file)?;
    let written = fs::read(&file);
    let written = written.map_err(|error| format!("cannot read {}: {error}", file.display()))?;
    let Ok(written) = String::from_utf8(written) else {
        return Err("The text from the editor is not UTF-8, so it was not taken.".into());
    };
    let mut lines = written.lines();
    let own: Vec<&str> = lines.by_ref().take_while(|line| *line != END).collect();
    Ok(own.join("\n").trim_end().into())
}

fn run(editor: &str, file: &Path) -> Result<(), String> {
    let command = format!("{editor} \"$@\"");
    let args = [
        "-c".as_ref(),
        command.as_ref(),
        editor.as_ref(),
        file.as_os_str(),
    ];
    let ended = Program::new("/bin/sh").on_terminal(&args)?;
    match ended.success() {
        true => Ok(()),
        false => Err(format!(
            "The editor \"{editor}\" has failed ({ended}), so the text is as it was."
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Given;
    use serde_json::json;

    /// The directory of a user with one open card, and what the view has of that
    fn one_card(scratch: &Scratch) -> (Cards, Value) {
        let given = Given {
            environment: [("XDG_STATE_HOME".into(), scratch.path().into())].into(),
            executable: "pefleet".into(),
            arguments: Vec::new(),
            dir: scratch.path().into(),
        };
        let cards = Cards::of(Some(&given)).unwrap();
        let card = json!({"name": "ask", "goal": null, "home": null, "dir": "/somewhere", "from": "me", "by": null,
            "asked_at": 5, "title": "T", "about": "A", "decide": "D", "recommend": "R", "unsure": "U",
            "stop": null, "commit": null, "files": ""});
        let card: Card = serde_json::from_value(card).unwrap();
        cards.lock(|| false).unwrap().write(&card).unwrap();
        let shown = shown(&cards);
        (cards, shown)
    }

    fn shown(cards: &Cards) -> Value {
        json!({"card": cards.all()[0]})
    }

    fn take(cards: &Cards) {
        let mut card = cards.all().remove(0);
        card.answers.last_mut().unwrap().taken_at = Some(now());
        cards.lock(|| false).unwrap().write(&card).unwrap();
    }

    #[test]
    fn nobody_answers_without_having_seen_the_answer_before() {
        let scratch = Scratch::new("test").unwrap();
        let (cards, old) = one_card(&scratch);
        give(&cards, &old, Say::No, "").unwrap();
        let refused = give(&cards, &old, Say::Yes, "").unwrap_err();
        assert!(refused.contains("already"), "{refused}");
        let waiting = shown(&cards);
        take(&cards);
        // Neither the opposite nor the same once more
        for say in [Say::Yes, Say::No, Say::Text("a")] {
            let refused = give(&cards, &old, say, "").unwrap_err();
            assert!(refused.contains("Look at that first"), "{refused}");
        }
        let late = give(&cards, &waiting, Say::Back, "").unwrap_err();
        assert!(late.contains("Too late"), "{late}");
        assert_eq!(cards.all()[0].answers.len(), 1);
        // Whoever has seen it can say more.
        give(&cards, &shown(&cards), Say::Text("a"), "").unwrap();
        // This is not the answer that was on the screen.
        let refused = give(&cards, &waiting, Say::Back, "").unwrap_err();
        assert!(refused.contains("another answer"), "{refused}");
        give(&cards, &shown(&cards), Say::Back, "").unwrap();
        assert_eq!(cards.all()[0].answers.len(), 1);
    }
}
