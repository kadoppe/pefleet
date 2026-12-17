//! What `serde` does not do by itself with a JSON document

use std::ops::Deref;

use serde::Deserialize;
use serde::de::{DeserializeOwned, Deserializer, Error};
use serde_json::{Map, Value};

/// A type that is only read from an object. Without this, an array with the values in the order of the fields would do too.
#[derive(Debug, PartialEq)]
pub struct Object<T>(pub T);

impl<'de, T: DeserializeOwned> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let object = Map::<String, Value>::deserialize(deserializer)?;
        let read = T::deserialize(Value::Object(object));
        read.map(Object).map_err(D::Error::custom)
    }
}

impl<T> Deref for Object<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

/// For a field that can be `null`: with `deserialize_with`, it has to be there. Otherwise a missing one would count as `null`.
pub fn given<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::deserialize(deserializer)
}

/// The one document in this text, as far as it can be read
///
/// Some programs cut a text in the middle of an emoji, and bytes get lost. Then a character is unknown, which is no reason to
/// miss everything else. `serde_json` refuses both.
pub fn read(text: &[u8]) -> Option<Value> {
    let text = String::from_utf8_lossy(text);
    // Some editors write this mark at the beginning of a file.
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let value = serde_json::from_str(text).or_else(|_| serde_json::from_str(&mended(text)));
    value.ok()
}

/// The text with an unknown character for every escaped half of a surrogate pair that has lost its other half
fn mended(text: &str) -> String {
    let half = |at: &str| {
        let digits = at.strip_prefix("\\u")?.get(..4)?;
        u32::from_str_radix(digits, 16).ok()
    };
    let mut mended = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('\\') {
        mended.push_str(&rest[..start]);
        rest = &rest[start..];
        let length = match half(rest) {
            Some(0xd800..0xdc00) if matches!(half(&rest[6..]), Some(0xdc00..0xe000)) => 12,
            Some(0xd800..0xe000) => {
                mended.push_str("\\ufffd");
                rest = &rest[6..];
                continue;
            }
            // The backslash and what it escapes
            _ => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
        };
        mended.push_str(&rest[..length]);
        rest = &rest[length..];
    }
    mended + rest
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_can_be_read_is_read() {
        for (text, expected) in [
            (r#"["\ud83d\ude00"]"#, "\u{1f600}"),
            (r#"["\ude00b"]"#, "\u{fffd}b"),
            (r#"["a\ud83d"]"#, "a\u{fffd}"),
            (
                r#"["\ud83d\ud83d\ude00\ude00"]"#,
                "\u{fffd}\u{1f600}\u{fffd}",
            ),
            (r#"["\ud83d\n\\ude00"]"#, "\u{fffd}\n\\ude00"),
            (r#"["\ud83dü"]"#, "\u{fffd}ü"),
        ] {
            assert_eq!(read(text.as_bytes()), Some(json!([expected])), "{text}");
        }
        assert_eq!(read("\u{feff}[1]".as_bytes()), Some(json!([1])));
        assert_eq!(read(b"[\"a\xff\"]"), Some(json!(["a\u{fffd}"])));
    }

    #[test]
    fn what_is_no_document_stays_none() {
        for text in [
            "",
            "{",
            "\\",
            r#""\"#,
            r#""\ud83"#,
            r#""\ud83d"#,
            "{} {}",
            "\"\n\"",
        ] {
            assert_eq!(read(text.as_bytes()), None, "{text}");
        }
    }
}
