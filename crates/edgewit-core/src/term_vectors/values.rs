//! The values that a `_source` has at a path, as text: OpenSearch's `XContentMapValues.extractRawValues`.

use serde_json::{Map, Value};

use crate::ingest::java::double_string;

/// The values at the dotted `path` of `source`. A key may have dots itself, and what stands above the end of the path and
/// is no object counts too: `title.raw` finds the value of `title`.
pub fn at(source: &Map<String, Value>, path: &str) -> Vec<String> {
    let mut found = Vec::new();
    each(source, path, &mut |value, _| {
        found.push(match value {
            Value::String(text) => text.clone(),
            Value::Number(number) if number.is_f64() => {
                double_string(number.as_f64().unwrap_or_default())
            }
            value => value.to_string(),
        });
    });
    found
}

/// The values at exactly the dotted `path` of `source`, as a `terms` lookup finds them.
pub fn exactly_at(source: &Map<String, Value>, path: &str) -> Vec<Value> {
    let mut found = Vec::new();
    each(source, path, &mut |value, rest| {
        if rest.is_empty() {
            found.push(value.clone());
        }
    });
    found
}

/// Shows `seen` each value on the way of the dotted `path` that is no object, with what is left of the path there.
fn each(source: &Map<String, Value>, path: &str, seen: &mut dyn FnMut(&Value, &[&str])) {
    let path: Vec<&str> = path.split('.').collect();
    in_object(source, &path, seen);
}

fn in_object(object: &Map<String, Value>, path: &[&str], seen: &mut dyn FnMut(&Value, &[&str])) {
    // The shortest key that is there.
    let next = (1..=path.len()).find_map(|end| {
        let value = object.get(&path[..end].join("."))?;
        (!value.is_null()).then_some((value, &path[end..]))
    });
    if let Some((value, rest)) = next {
        in_value(value, rest, seen);
    }
}

fn in_value(value: &Value, rest: &[&str], seen: &mut dyn FnMut(&Value, &[&str])) {
    match value {
        Value::Null => {}
        Value::Object(object) => in_object(object, rest, seen),
        Value::Array(items) => {
            for item in items {
                in_value(item, rest, seen);
            }
        }
        value => seen(value, rest),
    }
}

#[cfg(test)]
mod tests;
