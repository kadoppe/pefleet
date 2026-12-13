//! Reading and comparing JSON values. The rules mean what jq does with a value, so the comments use its notation.

use serde_json::{Map as JsonMap, Value};
use std::cmp::Ordering;

pub type Map = JsonMap<String, Value>;

static NULL: Value = Value::Null;

/// `.key`. `null` if the key is absent, or if the value is not an object.
pub fn get<'a>(value: &'a Value, key: &str) -> &'a Value {
    value.get(key).unwrap_or(&NULL)
}

/// Does `value // other` keep the value? 0 and "" count, `null` and `false` do not.
pub fn truthy(value: &Value) -> bool {
    !matches!(value, Value::Null | Value::Bool(false))
}

/// `value // other`
pub fn alt<'a>(value: &'a Value, other: &'a Value) -> &'a Value {
    if truthy(value) { value } else { other }
}

/// The elements of an array, and nothing for any other value
pub fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// A number as whole seconds, or 0
pub fn int(value: &Value) -> i64 {
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|f| f as i64))
        .unwrap_or(0)
}

/// `==`. Unlike the one of `Value`, it finds 1 and 1.0 equal.
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, x)| y.get(k).is_some_and(|y| same(x, y)))
        }
        _ => order(a, b) == Ordering::Equal,
    }
}

/// The order in which jq sorts
pub fn order(a: &Value, b: &Value) -> Ordering {
    fn rank(v: &Value) -> u8 {
        match v {
            Value::Null => 0,
            Value::Bool(false) => 1,
            Value::Bool(true) => 2,
            Value::Number(_) => 3,
            Value::String(_) => 4,
            Value::Array(_) => 5,
            Value::Object(_) => 6,
        }
    }
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_i64(), y.as_i64()) {
            (Some(x), Some(y)) => x.cmp(&y),
            _ => x
                .as_f64()
                .partial_cmp(&y.as_f64())
                .unwrap_or(Ordering::Equal),
        },
        (Value::String(x), Value::String(y)) => x.cmp(y),
        (Value::Array(x), Value::Array(y)) => x
            .iter()
            .zip(y)
            .map(|(x, y)| order(x, y))
            .find(|o| o.is_ne())
            .unwrap_or_else(|| x.len().cmp(&y.len())),
        (Value::Object(x), Value::Object(y)) => {
            // First the sets of keys, then the values in the order of the keys
            let sorted = |m: &Map| {
                let mut keys: Vec<String> = m.keys().cloned().collect();
                keys.sort();
                keys
            };
            let (kx, ky) = (sorted(x), sorted(y));
            kx.cmp(&ky).then_with(|| {
                kx.iter()
                    .map(|k| order(&x[k], &y[k]))
                    .find(|o| o.is_ne())
                    .unwrap_or(Ordering::Equal)
            })
        }
        _ => rank(a).cmp(&rank(b)),
    }
}

/// `"\(value)"`
pub fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// `unique` for strings
pub fn unique(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_are_equal_by_value() {
        assert!(same(&json!({"a": [1, 2.0]}), &json!({"a": [1.0, 2]})));
        assert!(!same(&json!(1), &json!(1.5)));
        assert!(!same(&json!(null), &json!(false)));
    }

    #[test]
    fn values_sort_as_in_jq() {
        // The output of: jq 'sort'
        let sorted = json!([
            null, false, true, -1, 0.5, 2, "", "B", "a", "é", [], [1], [1, 0], {}, {"a": 2}, {"a": 1, "b": 0}, {"b": 0}
        ]);
        let mut values = items(&sorted).to_vec();
        values.reverse();
        values.sort_by(order);
        assert_eq!(Value::from(values), sorted);
    }
}
