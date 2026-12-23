//! Mappings of legacy templates over each other, which OpenSearch joins in another way than those of composable ones.

use serde_json::{Map, Value};

/// `own` with what only `under` has: objects key by key. A list of named objects, such as `dynamic_templates`, has those of
/// `own` first, each filled up from its namesake; another list has the items of `under` first.
#[must_use]
pub(super) fn over(under: &Value, own: &Value) -> Value {
    match (under, own) {
        (Value::Object(under), Value::Object(own)) => {
            let mut out = under.clone();
            for (key, value) in own {
                let value = under
                    .get(key)
                    .map_or_else(|| value.clone(), |under| over(under, value));
                out.insert(key.clone(), value);
            }
            Value::Object(out)
        }
        (Value::Array(under), Value::Array(own)) => {
            if let (Some(under), Some(own)) = (named(under), named(own)) {
                return named_over(under, &own).into();
            }
            let mut out = under.clone();
            for item in own {
                if !out.contains(item) {
                    out.push(item.clone());
                }
            }
            out.into()
        }
        _ => own.clone(),
    }
}

/// The items when each is an object with one key.
fn named(items: &[Value]) -> Option<Vec<&Map<String, Value>>> {
    let each = items
        .iter()
        .map(|item| item.as_object().filter(|item| item.len() == 1));
    each.collect()
}

fn named_over(under: Vec<&Map<String, Value>>, own: &[&Map<String, Value>]) -> Vec<Value> {
    let mut out: Vec<Value> = own
        .iter()
        .map(|item| Value::Object((*item).clone()))
        .collect();
    for item in under {
        let item = Value::Object(item.clone());
        let is_same = |other: &&mut Value| {
            other.as_object().map(|other| other.keys().next())
                == item.as_object().map(|item| item.keys().next())
        };
        match out.iter_mut().find(is_same) {
            Some(own) => *own = over(&item, own),
            None => out.push(item),
        }
    }
    out
}
