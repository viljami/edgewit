//! Merging the answers of the nodes a request ran on.

use serde_json::Value;

/// Adds to `into` what only `other` says. What both say stays as it is.
pub fn fill(into: &mut Value, other: Value) {
    if let (Value::Object(into), Value::Object(other)) = (into, other) {
        for (key, value) in other {
            match into.get_mut(&key) {
                Some(known) => fill(known, value),
                None => {
                    into.insert(key, value);
                }
            }
        }
    }
}

/// Adds `other`'s counts to `into`: numbers add (`took` keeps the larger), lists concatenate, flags or.
pub fn sum_into(into: &mut Value, other: Value) {
    match (into, other) {
        (Value::Object(into), Value::Object(other)) => {
            for (key, value) in other {
                match into.get_mut(&key) {
                    Some(Value::Number(a)) if key == "took" => {
                        if let (Some(x), Some(y)) = (a.as_u64(), value.as_u64()) {
                            *a = x.max(y).into();
                        }
                    }
                    Some(existing) => sum_into(existing, value),
                    None => {
                        into.insert(key, value);
                    }
                }
            }
        }
        (Value::Number(a), Value::Number(b)) => {
            if let (Some(x), Some(y)) = (a.as_i64(), b.as_i64())
                && x >= 0
                && y >= 0
            {
                *a = (x + y).into();
            }
        }
        (Value::Array(a), Value::Array(b)) => a.extend(b),
        (Value::Bool(a), Value::Bool(b)) => *a |= b,
        _ => {}
    }
}
