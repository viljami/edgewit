//! Java's `String.hashCode`, and the order in which a `HashMap` hands out its keys: OpenSearch's answers show it where it
//! keeps fields in one.

use serde_json::{Map, Value};

/// `text.hashCode()`.
#[must_use]
pub fn hash(text: &str) -> i32 {
    text.encode_utf16().fold(0_i32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(i32::from(unit))
    })
}

/// Puts `items`, which stand in the order they are inserted, in the order a Java `HashMap` with their `key`s iterates: by
/// bucket of the hash, spread as `HashMap.hash` does, in a table grown from 16 by doubling while more than three quarters
/// full.
pub fn in_map_order<T>(items: &mut [T], key: impl Fn(&T) -> &str) {
    let mut capacity = 16;
    while items.len() * 4 > capacity * 3 {
        capacity *= 2;
    }
    by_bucket(items, key, capacity);
}

/// Puts `items`, which stand in the order of the map they are copied from, in the order that Java's `new HashMap(map)`
/// iterates: its table is the smallest that is not more than three quarters full.
pub fn in_copy_order<T>(items: &mut [T], key: impl Fn(&T) -> &str) {
    let capacity = (items.len() * 4).div_ceil(3).next_power_of_two();
    by_bucket(items, key, capacity);
}

/// Sorts `items` by the bucket that each has in a table of `capacity`, a power of 2.
fn by_bucket<T>(items: &mut [T], key: impl Fn(&T) -> &str, capacity: usize) {
    let last = u32::try_from(capacity - 1).unwrap_or(u32::MAX);
    items.sort_by_key(|item| {
        let hash = hash(key(item)).cast_unsigned();
        (hash ^ (hash >> 16)) & last
    });
}

/// The entries of `map` in the order of a new `HashMap` that got them all at once, by `putAll`: its table is no larger than
/// they need.
#[must_use]
pub fn copied(map: &Map<String, Value>) -> Vec<(&str, &Value)> {
    let mut entries = entries(map);
    in_copy_order(&mut entries, |(key, _)| key);
    entries
}

/// The entries of `map` in the order a `HashMap` hands them out. Those of one bucket are in the order of their keys, as `map`
/// does not know which came first.
#[must_use]
pub fn entries(map: &Map<String, Value>) -> Vec<(&str, &Value)> {
    let mut entries: Vec<_> = map
        .iter()
        .map(|(key, value)| (key.as_str(), value))
        .collect();
    in_map_order(&mut entries, |(key, _)| key);
    entries
}

/// `value` as Java's `toString` writes the maps and lists that it reads JSON into: `{unmatch=b, mapping={type=keyword}}`.
#[must_use]
pub fn shown(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let entries = entries(map).into_iter();
            let entries: Vec<String> = entries
                .map(|(key, value)| format!("{key}={}", shown(value)))
                .collect();
            format!("{{{}}}", entries.join(", "))
        }
        Value::Array(items) => {
            let entries: Vec<String> = items.iter().map(shown).collect();
            format!("[{}]", entries.join(", "))
        }
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests;
