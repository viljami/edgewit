//! Values in the source of a hit, by paths with dots, as OpenSearch's neural plugin finds them.

use std::borrow::Cow;

use serde_json::{Map, Value, json};

/// What `source` has at `path`. Of the objects in a list, it is the list of what each has there.
pub fn value(source: &Map<String, Value>, path: &str) -> Option<Value> {
    let mut keys = path.split('.');
    let mut found = Cow::Borrowed(source.get(keys.next()?)?);
    let mut is_of_list = false;
    for key in keys {
        found = match found {
            Cow::Borrowed(Value::Object(map)) => Cow::Borrowed(map.get(key)?),
            list => {
                is_of_list = true;
                let items = list.as_array()?.iter();
                let values = items.filter_map(|item| item.as_object()?.get(key));
                let values: Vec<Value> = values.filter(|value| !value.is_null()).cloned().collect();
                if values.is_empty() {
                    return None;
                }
                Cow::Owned(values.into())
            }
        };
    }
    let has_texts = found.get(0).is_some_and(Value::is_string);
    match found.into_owned() {
        Value::Null => None,
        // OpenSearch puts a list of texts into another list.
        list if has_texts && !is_of_list => Some(json!([list])),
        value => Some(value),
    }
}

/// Removes what `source` has at `path`, and the objects that are empty then.
pub fn remove(source: &mut Map<String, Value>, path: &str) {
    let Some((first, rest)) = path.split_once('.') else {
        source.remove(path);
        return;
    };
    if let Some(Value::Object(inner)) = source.get_mut(first) {
        remove(inner, rest);
        if inner.is_empty() {
            source.remove(first);
        }
    }
}

#[cfg(test)]
mod tests;
