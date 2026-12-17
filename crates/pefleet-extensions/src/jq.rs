//! What jq does with values and texts, where `serde_json` and Rust do it otherwise. Files that scripts with jq have written,
//! and copies of these scripts read, are taken as jq takes them: what is missing is `null`, and numbers are equal by their
//! value. Lengths count characters, and the classes of characters are those of jq's regular expressions.

use std::cmp::Ordering;

use serde_json::Value;

use crate::json;

static NULL: Value = Value::Null;

/// `.key` as jq takes it: of nothing, it is nothing. Of something else than an object, it is an error, which is `None`.
pub fn at<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Null => Some(&NULL),
        Value::Object(all) => Some(all.get(key).unwrap_or(&NULL)),
        _ => None,
    }
}

/// The same for a path of keys, such as `.done.how`
pub fn path<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().try_fold(value, |value, key| at(value, key))
}

/// The same, with nothing for an error. That is what a script gets when it reads such a value with `jq -r ... // empty`.
pub fn get<'a>(value: &'a Value, keys: &[&str]) -> &'a Value {
    path(value, keys).unwrap_or(&NULL)
}

/// `.[]` of an array, or of the values of an object. Of anything else it is an error.
pub fn each(value: &Value) -> Option<Vec<&Value>> {
    match value {
        Value::Array(all) => Some(all.iter().collect()),
        Value::Object(all) => Some(all.values().collect()),
        _ => None,
    }
}

/// Is it true for jq? Everything is, but `null` and `false`.
pub fn is_true(value: &Value) -> bool {
    !matches!(value, Value::Null | Value::Bool(false))
}

/// The order of jq: `null`, `false`, `true`, numbers, texts, arrays, objects
pub fn compare(one: &Value, other: &Value) -> Ordering {
    let kind = |value: &Value| match value {
        Value::Null => 0,
        Value::Bool(false) => 1,
        Value::Bool(true) => 2,
        Value::Number(_) => 3,
        Value::String(_) => 4,
        Value::Array(_) => 5,
        Value::Object(_) => 6,
    };
    match (one, other) {
        (Value::Number(one), Value::Number(other)) => {
            let (one, other) = (one.as_f64().unwrap_or(0.0), other.as_f64().unwrap_or(0.0));
            one.partial_cmp(&other).unwrap_or(Ordering::Equal)
        }
        (Value::String(one), Value::String(other)) => one.cmp(other),
        (Value::Array(one), Value::Array(other)) => {
            for (one, other) in one.iter().zip(other) {
                let order = compare(one, other);
                if order != Ordering::Equal {
                    return order;
                }
            }
            one.len().cmp(&other.len())
        }
        (Value::Object(one), Value::Object(other)) => {
            let (mine, theirs) = (sorted_keys(one), sorted_keys(other));
            let order = mine.cmp(&theirs);
            if order != Ordering::Equal {
                return order;
            }
            for key in mine {
                let order = compare(&one[key], &other[key]);
                if order != Ordering::Equal {
                    return order;
                }
            }
            Ordering::Equal
        }
        _ => kind(one).cmp(&kind(other)),
    }
}

fn sorted_keys(all: &serde_json::Map<String, Value>) -> Vec<&String> {
    let mut keys: Vec<&String> = all.keys().collect();
    keys.sort();
    keys
}

/// `==` of jq
pub fn same(one: &Value, other: &Value) -> bool {
    compare(one, other) == Ordering::Equal
}

/// Is the value in this list, as `IN(...)` of jq says?
pub fn is_in(value: &Value, list: &[&Value]) -> bool {
    list.iter().any(|one| same(value, one))
}

/// The value in a text, as `\(...)` of jq puts it there: a text as it is, anything else in one line of JSON
pub fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => String::from_utf8_lossy(&json::as_jq_writes(other)).into(),
    }
}

/// What `jq -r 'X // empty'` prints of a value: nothing for `null` and `false`
pub fn raw(value: &Value) -> String {
    match is_true(value) {
        true => text(value),
        false => String::new(),
    }
}

/// `$one - $other` of two arrays: what is in the first and not in the second. `None` if one is no array.
pub fn without(one: &Value, other: &Value) -> Option<Vec<Value>> {
    let (Value::Array(one), Value::Array(other)) = (one, other) else {
        return None;
    };
    let left = one
        .iter()
        .filter(|value| !other.iter().any(|known| same(value, known)));
    Some(left.cloned().collect())
}

/// The value with the keys of every object in their order, as `jq -S` writes it
pub fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(all) => {
            let mut keys: Vec<&String> = all.keys().collect();
            keys.sort();
            let all = keys.into_iter().map(|key| (key.clone(), sorted(&all[key])));
            Value::Object(all.collect())
        }
        Value::Array(all) => Value::Array(all.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

/// A value as `@tsv` of jq writes it into a column, or `None` for an array or an object
pub fn tsv(value: &Value) -> Option<String> {
    Some(match value {
        Value::Null => String::new(),
        Value::String(text) => {
            let mut column = String::with_capacity(text.len());
            for c in text.chars() {
                match c {
                    '\\' => column.push_str("\\\\"),
                    '\t' => column.push_str("\\t"),
                    '\n' => column.push_str("\\n"),
                    '\r' => column.push_str("\\r"),
                    c => column.push(c),
                }
            }
            column
        }
        Value::Array(_) | Value::Object(_) => return None,
        other => text(other),
    })
}

/// `length` of any value: of a text its characters, of a number its amount, of nothing 0. `None` for `true` and `false`.
pub fn length_of(value: &Value) -> Option<i64> {
    Some(match value {
        Value::Null => 0,
        Value::Bool(_) => return None,
        Value::Number(n) => n.as_f64()?.abs() as i64,
        Value::String(text) => length(text) as i64,
        Value::Array(all) => all.len() as i64,
        Value::Object(all) => all.len() as i64,
    })
}

/// `{a, b}` of jq: these keys of an object, or all of them nothing. `None` for anything else.
pub fn pick(value: &Value, keys: &[&str]) -> Option<Value> {
    let picked = keys
        .iter()
        .map(|key| Some((key.to_string(), at(value, key)?.clone())));
    Some(Value::Object(picked.collect::<Option<_>>()?))
}

/// `$one + $other` of two objects: the keys of the second win, and keep the place of those of the first
pub fn merged(
    mut one: serde_json::Map<String, Value>,
    other: serde_json::Map<String, Value>,
) -> serde_json::Map<String, Value> {
    for (key, value) in other {
        one.insert(key, value);
    }
    one
}

/// `length` of a text, which counts characters
pub fn length(text: &str) -> usize {
    text.chars().count()
}

/// `.[:n]` of a text, which counts characters
pub fn first(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// `\s` of jq
pub fn is_blank(c: char) -> bool {
    c.is_whitespace()
}

/// `\p{Cc}` of jq: a control character
pub fn is_control(c: char) -> bool {
    c.is_control()
}

/// `(?![\x{200c}\x{200d}])\p{Cf}` of jq: a character that formats others and is not seen itself, but for the two that join
/// or part letters, which some languages need. These are those that jq 1.8.2 finds.
pub fn is_unseen(c: char) -> bool {
    matches!(
        u32::from(c),
        0xAD | 0x600..=0x605
            | 0x61C
            | 0x6DD
            | 0x70F
            | 0x890..=0x891
            | 0x8E2
            | 0x180E
            | 0x200B
            | 0x200E..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0001
            | 0xE0020..=0xE007F
    )
}

/// What `$` matches at in jq: the end, or before a line end that is the last character
pub fn before_the_end(text: &str) -> &str {
    text.strip_suffix('\n').unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn values_are_compared_as_jq_compares_them() {
        let ordered = [
            json!(null),
            json!(false),
            json!(true),
            json!(-1),
            json!(1.5),
            json!(2),
            json!("#11"),
            json!("#9"),
            json!([]),
            json!([1]),
            json!({}),
            json!({"a": 2}),
            json!({"b": 1}),
        ];
        for pair in ordered.windows(2) {
            assert_eq!(compare(&pair[0], &pair[1]), Ordering::Less, "{pair:?}");
        }
        assert!(same(&json!(1), &json!(1.0)));
        assert!(same(
            &json!({"a": 1, "b": [2]}),
            &json!({"b": [2.0], "a": 1})
        ));
    }

    #[test]
    fn a_value_in_a_text_is_written_as_jq_writes_it() {
        assert_eq!(text(&json!("a\u{7f}")), "a\u{7f}");
        assert_eq!(text(&json!(["a\u{7f}"])), "[\"a\\u007f\"]");
        assert_eq!(text(&json!(null)), "null");
        assert_eq!(text(&json!(12)), "12");
        assert_eq!(
            (raw(&json!(false)), raw(&json!(0))),
            (String::new(), "0".into())
        );
    }

    #[test]
    fn what_is_missing_is_nothing() {
        let value = json!({"a": {"b": 1}, "c": "x"});
        assert_eq!(path(&value, &["a", "b"]), Some(&json!(1)));
        assert_eq!(path(&value, &["d", "e"]), Some(&json!(null)));
        assert_eq!(path(&value, &["c", "e"]), None);
        assert_eq!(
            without(&json!([1, 2, 3, 2]), &json!([2.0])),
            Some(vec![json!(1), json!(3)])
        );
    }

    #[test]
    fn keys_are_sorted_everywhere() {
        let value = json!({"b": [{"d": 1, "c": 2}], "a": null});
        let written = String::from_utf8(json::as_jq_writes(&sorted(&value))).unwrap();
        assert_eq!(written, r#"{"a":null,"b":[{"c":2,"d":1}]}"#);
    }

    #[test]
    fn characters_are_counted() {
        assert_eq!((length("ét"), first("étés", 2)), (2, "ét".into()));
        assert!(is_unseen('\u{200b}') && !is_unseen('\u{200c}') && is_unseen('\u{202e}'));
        assert!(is_blank('\u{3000}') && !is_blank('\u{1c}'));
        assert_eq!(before_the_end("a\n"), "a");
        assert_eq!(tsv(&json!("a\tb\\\n")), Some("a\\tb\\\\\\n".into()));
        assert_eq!(
            (tsv(&json!(null)), tsv(&json!(12)), tsv(&json!([]))),
            (Some(String::new()), Some("12".into()), None)
        );
        assert_eq!(
            (
                length_of(&json!("ét")),
                length_of(&json!(-3)),
                length_of(&json!(null))
            ),
            (Some(2), Some(3), Some(0))
        );
    }
}
