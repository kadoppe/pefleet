//! A receipt can never authorize an effect. Compare only submitted choices.
use serde::{Deserialize, Serialize};

#[derive(PartialEq, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Held,
    Reserved,
    Applied,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub snapshot: String,
    pub state: State,
    pub choice: String,
    pub replies: Vec<String>,
    pub messages: Vec<String>,
    pub token: String,
}

pub enum Decision {
    Hold,
    Reserve,
    Check,
    Applied,
}

/// Inputs are opaque references scoped by the caller to one revision and action.
/// A second observer cannot repeat an interrupted reservation.
pub fn decide(
    previous: Option<&Record>,
    inbox: Option<&str>,
    chat: Option<&str>,
    correction: Option<&str>,
    replies: &[String],
) -> Decision {
    if let Some(record) = previous {
        match record.state {
            State::Reserved => return Decision::Check,
            State::Applied => {
                return if correction.is_none()
                    && chat.or(inbox) == Some(&record.choice)
                    && inbox.is_none_or(|answer| answer == record.choice)
                {
                    Decision::Applied
                } else {
                    Decision::Check
                };
            }
            State::Held => {
                return if correction == Some(&record.token)
                    && chat.is_some()
                    && record.replies == replies
                {
                    Decision::Reserve
                } else {
                    Decision::Hold
                };
            }
        }
    }
    if correction.is_some()
        || (chat.is_some() && inbox.is_some() && chat != inbox)
        || (chat.is_none() && inbox.is_none())
    {
        Decision::Hold
    } else {
        Decision::Reserve
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn equal_choices_coalesce_but_only_an_identified_correction_resolves_a_conflict() {
        assert!(matches!(
            decide(None, Some("a"), Some("a"), None, &[]),
            Decision::Reserve
        ));
        let held = Record {
            snapshot: "current".into(),
            state: State::Held,
            choice: "a".into(),
            replies: vec![],
            messages: vec![],
            token: "t".into(),
        };
        assert!(matches!(
            decide(Some(&held), Some("a"), Some("b"), None, &[]),
            Decision::Hold
        ));
        assert!(matches!(
            decide(
                Some(&held),
                Some("a"),
                Some("b"),
                Some("t"),
                &["new".into()]
            ),
            Decision::Hold
        ));
    }
}
