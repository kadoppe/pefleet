//! What `serde` does not do by itself with a JSON document

use std::ops::Deref;

use serde::de::{DeserializeOwned, Deserializer, Error};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A type that is only read from an object. Without this, an array with the values in the order of the fields would do too.
#[derive(Clone, Debug, PartialEq)]
pub struct Object<T>(pub T);

impl<T: Serialize> Serialize for Object<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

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

/// The one document in this text, as jq reads it: a byte that is no text is an unknown character, and a mark at the
/// beginning is left out. Unlike jq, this takes no half of an emoji.
pub fn lossy(text: &[u8]) -> Option<Value> {
    let text = String::from_utf8_lossy(text);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    serde_json::from_str(text).ok()
}

/// A value in one line, as `jq -c` writes it. That differs from `serde_json` only in DEL, which jq writes as `\u007f`.
/// No other byte of the output can be DEL, so it is in a text.
pub fn as_jq_writes(value: &impl Serialize) -> Vec<u8> {
    let text = serde_json::to_vec(value).expect("a value of our own types can be written");
    let mut written = Vec::with_capacity(text.len());
    for byte in text {
        match byte {
            0x7f => written.extend(b"\\u007f"),
            _ => written.push(byte),
        }
    }
    written
}

/// A value on several lines, as `jq` writes it without `-c`
pub fn as_jq_writes_pretty(value: &impl Serialize) -> Vec<u8> {
    let text = serde_json::to_vec_pretty(value).expect("a value of our own types can be written");
    let mut written = Vec::with_capacity(text.len());
    for byte in text {
        match byte {
            0x7f => written.extend(b"\\u007f"),
            _ => written.push(byte),
        }
    }
    written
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
    fn jq_writes_del_otherwise() {
        let value = json!({"a\u{7f}": ["\u{7f}\u{0}\u{1f}\n\"\\/\u{2028}é", 1, null]});
        let written = String::from_utf8(as_jq_writes(&value)).unwrap();
        assert_eq!(
            written,
            r#"{"a\u007f":["\u007f\u0000\u001f\n\"\\/\u{2028}é",1,null]}"#
                .replace("\\u{2028}", "\u{2028}")
        );
        assert_eq!(
            lossy(b"\xef\xbb\xbf[\"a\xff\"]"),
            Some(json!(["a\u{fffd}"]))
        );
        assert_eq!(lossy(br#"["\ud83d"]"#), None);
        let pretty = String::from_utf8(as_jq_writes_pretty(
            &json!({"a": ["\u{7f}"], "b": {}, "c": []}),
        ))
        .unwrap();
        assert_eq!(
            pretty,
            "{\n  \"a\": [\n    \"\\u007f\"\n  ],\n  \"b\": {},\n  \"c\": []\n}"
        );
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
