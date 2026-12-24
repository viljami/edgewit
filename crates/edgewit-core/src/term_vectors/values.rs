//! The values that a `_source` has at a path, as text: OpenSearch's `XContentMapValues.extractRawValues`.

use serde_json::{Map, Value};

use crate::ingest::java::double_string;

/// The values at the dotted `path` of `source`. A key may have dots itself, and what stands above the end of the path and
/// is no object counts too: `title.raw` finds the value of `title`.
pub fn at(source: &Map<String, Value>, path: &str) -> Vec<String> {
    let path: Vec<&str> = path.split('.').collect();
    let mut found = Vec::new();
    in_object(source, &path, &mut found);
    found
}

fn in_object(object: &Map<String, Value>, path: &[&str], found: &mut Vec<String>) {
    // The shortest key that is there.
    let next = (1..=path.len()).find_map(|end| {
        let value = object.get(&path[..end].join("."))?;
        (!value.is_null()).then_some((value, &path[end..]))
    });
    if let Some((value, rest)) = next {
        in_value(value, rest, found);
    }
}

fn in_value(value: &Value, rest: &[&str], found: &mut Vec<String>) {
    match value {
        Value::Null => {}
        Value::Object(object) => in_object(object, rest, found),
        Value::Array(items) => {
            for item in items {
                in_value(item, rest, found);
            }
        }
        Value::String(text) => found.push(text.clone()),
        Value::Number(number) if number.is_f64() => {
            found.push(double_string(number.as_f64().unwrap_or_default()));
        }
        value => found.push(value.to_string()),
    }
}

#[cfg(test)]
mod tests;
