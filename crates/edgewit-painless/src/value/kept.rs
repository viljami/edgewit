//! How much a script leaves for the next one.

use std::{collections::HashSet, rc::Rc};

use super::Value;

/// About how many bytes an object takes besides what it holds.
const OBJECT: usize = 64;

/// About how many bytes `values` take together, with all that they hold.
#[must_use]
pub fn weight(values: &[Value]) -> usize {
    let mut seen = HashSet::new();
    let mut left: Vec<Value> = values.to_vec();
    let mut bytes = 0_usize;
    while let Some(value) = left.pop() {
        bytes = bytes.saturating_add(size_of::<Value>());
        match value {
            Value::Text(text) => bytes = bytes.saturating_add(text.len()),
            Value::Object(object) => {
                if !seen.insert(Rc::as_ptr(&object)) {
                    continue;
                }
                bytes = bytes.saturating_add(OBJECT + object.own());
                left.append(&mut object.all());
            }
            _ => {}
        }
    }
    bytes
}
