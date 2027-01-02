//! Closed v1 message types shared with the producer.
use serde::{Deserialize, Serialize};
pub const INVALID: &str = "Invalid card exchange. Check the pinned v1 contract";
pub(super) const LIMIT: u64 = 2 * 1024 * 1024;
pub fn id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_-".contains(&c))
}
pub(super) fn number(n: u64) -> bool {
    (1..=9_007_199_254_740_991).contains(&n)
}
pub(super) fn text(s: &str) -> bool {
    !s.trim().is_empty() && s.chars().count() <= 2048
}

// Typed objects reject duplicate keys before conversion to a JSON value.
// The server decides admission, including all text and evidence constraints.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Card {
    pub id: String,
    pub revision: u64,
    title: String,
    context: String,
    evidence: Vec<String>,
    risk: String,
    intent: Intent,
}
#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Intent {
    Question {
        response: String,
        effect: String,
        recommendation: String,
    },
    Review {
        response: String,
        approve: String,
        decline: String,
        recommendation: String,
    },
    Wait {
        response: String,
        condition: String,
    },
}
impl Card {
    pub fn parse(input: &str) -> Result<Self, String> {
        let c: Self = serde_json::from_str(input).map_err(|_| INVALID)?;
        if input.len() > LIMIT as usize
            || !id(&c.id)
            || !number(c.revision)
            || !match &c.intent {
                Intent::Question { response, .. } => response == "text",
                Intent::Review { response, .. } => response == "decision",
                Intent::Wait { response, .. } => response == "none",
            }
        {
            return Err(INVALID.into());
        }
        Ok(c)
    }
    pub fn kind(&self) -> &str {
        match self.intent {
            Intent::Question { .. } => "question",
            Intent::Review { .. } => "review",
            Intent::Wait { .. } => "wait",
        }
    }
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Event {
    pub(super) v: u64,
    #[serde(rename = "type")]
    pub(super) kind: String,
    pub(super) producer: String,
    pub card_id: String,
    pub revision: u64,
    pub event_id: String,
    pub sequence: u64,
    pub answer: Answer,
}
#[derive(Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Answer {
    Text { text: String },
    Decision { decision: String },
}
impl Answer {
    pub fn kind(&self) -> &str {
        match self {
            Self::Text { .. } => "question",
            Self::Decision { .. } => "review",
        }
    }
}
