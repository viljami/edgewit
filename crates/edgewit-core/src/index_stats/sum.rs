//! Adding the statistics of shards.

use serde_json::{Value, json};

use crate::units::time_text;

/// Adds `more` into `sum`: numbers add up, the newest time and the oldest age stay, and so do flags and what is below
/// zero, which stands for "none". Lists get longer.
pub fn add(sum: &mut Value, more: &Value) {
    let (sum, more) = match (sum, more) {
        (Value::Object(sum), Value::Object(more)) => (sum, more),
        (Value::Array(sum), Value::Array(more)) => {
            sum.extend_from_slice(more);
            return;
        }
        _ => return,
    };
    for (key, value) in more {
        let Some(known) = sum.get_mut(key) else {
            sum.insert(key.clone(), value.clone());
            continue;
        };
        if let (Some(a), Some(b)) = (known.as_u64(), value.as_u64()) {
            *known = json!(match key.as_str() {
                "max_last_index_request_timestamp" | "earliest_last_modified_age" => a.max(b),
                _ => a + b,
            });
        } else {
            add(known, value);
        }
    }
    let took = sum.get("time_in_millis").and_then(Value::as_i64);
    if let (Some(took), Some(shown)) = (took, sum.get_mut("getTime")) {
        *shown = json!(time_text(took));
    }
}

#[cfg(test)]
mod tests;
