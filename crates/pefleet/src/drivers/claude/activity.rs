//! What an agent does: a record for each message, call and result. The sessions are read from where the last look ended,
//! because they are long and somebody may look every second.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use serde_json::Value;

use super::{parts, record, seconds, subagents_of};
use crate::drivers::{Act, Call, Mark};

/// How many characters of a text are enough to see what a call is for
const ENOUGH: usize = 200;

/// Subagents write to files of their own.
pub fn since(session: &Path, mut mark: Mark, texts: bool) -> (Vec<Act>, Mark) {
    let mut acts = Vec::new();
    for file in [session.to_path_buf()]
        .into_iter()
        .chain(subagents_of(session))
    {
        let from = mark.0.get(&file).copied().unwrap_or(0);
        // One that cannot be read now may be readable the next time.
        let Ok((bytes, end)) = whole_lines(&file, from) else {
            continue;
        };
        let lines = bytes.split(|byte| *byte == b'\n');
        acts.extend(lines.filter_map(|line| act(&record(line)?, texts)));
        mark.0.insert(file, end);
    }
    // In a file, a result comes after its call, also if both are from the same second.
    acts.sort_by_key(|act| act.at);
    (acts, mark)
}

/// The lines after a place in a file, and where they end. The last line may still be written, so it has to wait for its
/// end.
pub(in crate::drivers) fn whole_lines(path: &Path, from: u64) -> io::Result<(Vec<u8>, u64)> {
    let mut file = File::open(path)?;
    // A file that has become shorter is another one.
    let from = if from > file.metadata()?.len() {
        0
    } else {
        from
    };
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let end = bytes.iter().rposition(|byte| *byte == b'\n');
    bytes.truncate(end.map_or(0, |end| end + 1));
    let end = from + bytes.len() as u64;
    Ok((bytes, end))
}

/// Nothing for the records with which Claude Code keeps its books
fn act(record: &Value, texts: bool) -> Option<Act> {
    if record["type"] != "user" && record["type"] != "assistant" {
        return None;
    }
    let id = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let calls = parts(record, "assistant", "tool_use").map(|call| Call {
        id: id(&call["id"]),
        tool: call["name"].as_str().unwrap_or("?").to_lowercase(),
        text: texts.then(|| purpose(&call["input"])).flatten(),
    });
    let results = parts(record, "user", "tool_result");
    Some(Act {
        at: seconds(record["timestamp"].as_str()?)?,
        calls: calls.collect(),
        results: results.map(|result| id(&result["tool_use_id"])).collect(),
    })
}

/// Only what is known to say what a call is for. Others can have a whole file or a prompt in them.
fn purpose(input: &Value) -> Option<String> {
    let keys = [
        "description",
        "command",
        "file_path",
        "notebook_path",
        "pattern",
        "path",
        "query",
        "url",
    ];
    let texts = keys.iter().filter_map(|key| input[*key].as_str());
    let mut texts = texts.map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "));
    let text = texts.find(|text| !text.is_empty())?;
    Some(text.chars().take(ENOUGH).collect())
}
