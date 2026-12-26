use serde_json::Value;

pub fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

pub fn number(value: &Value, key: &str) -> Option<i64> {
    value[key].as_i64()
}

pub fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}

pub fn words<'a>(value: &'a Value, key: &str) -> Vec<&'a str> {
    list(value, key).iter().filter_map(Value::as_str).collect()
}

/// Where the changes of a goal are, and between which commits. The object can come from a file that anybody has written,
/// so nothing else in there counts, and nothing that git could take for an option.
pub fn diff(goal: &Value) -> Option<(&str, &str)> {
    match words(goal, "diff")[..] {
        ["git", "-C", dir, "diff", between] if !between.starts_with('-') => Some((dir, between)),
        _ => None,
    }
}
