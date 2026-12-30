//! How much memory values take, for those that are kept from one run of a script to the next.

use std::{collections::HashSet, rc::Rc};

use super::{Object, Value};

/// What an allocation keeps besides what is in it: how many share it.
const SHARED: usize = 16;

/// About how much memory values take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Weight {
    /// How many bytes they take together, with all that they hold.
    pub bytes: usize,
    /// How many of those are the places for the items of one list, map or text. It moves to a place of twice the size once it
    /// is full, and has both until then.
    pub largest: usize,
}

/// What `values` take together, with all that they hold.
#[must_use]
pub fn weight(values: &[Value]) -> Weight {
    let mut seen = HashSet::new();
    // Objects alone, since a copy of all that a large list holds would be as large.
    let mut left = Vec::new();
    let (mut bytes, mut largest) = (0_usize, 0_usize);
    let mut count = |value: &Value, left: &mut Vec<Rc<Object>>| {
        bytes = bytes.saturating_add(size_of::<Value>());
        match value {
            Value::Text(text) => bytes = bytes.saturating_add(SHARED + text.len()),
            Value::Object(object) if seen.insert(Rc::as_ptr(object)) => {
                bytes = bytes.saturating_add(SHARED + size_of::<Object>() + object.own());
                largest = largest.max(object.places());
                left.push(Rc::clone(object));
            }
            _ => {}
        }
    };
    for value in values {
        count(value, &mut left);
    }
    while let Some(object) = left.pop() {
        object.each(&mut |value| count(value, &mut left));
    }
    Weight { bytes, largest }
}
