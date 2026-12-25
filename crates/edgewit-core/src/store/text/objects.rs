//! Where the texts of each `nested` object are among those of its document (ADR 0274).

use std::collections::BTreeMap;

use tantivy::schema::OwnedValue;

use crate::{
    fields::{Indexed, Side},
    search::nested::{MOST_OBJECTS, is_under},
};

/// The texts of a path that are in objects.
#[derive(Default)]
pub struct InObjects {
    /// The object of each text.
    of: Vec<usize>,
    /// How many positions the texts of each object take after those before, and their length.
    told: Vec<[u32; 2]>,
    /// Where the texts so far end.
    end: u32,
    /// The object of the last word.
    at: usize,
    /// Where the texts of the objects before it end.
    start: u32,
    /// Whether positions cannot tell objects apart.
    is_mixed: bool,
}

/// The texts of `values` that are in objects of one `nested` field, by their path.
pub fn of(values: &[(String, Indexed)]) -> BTreeMap<&str, InObjects> {
    /// How many objects of a `nested` field there are so far, and whether the last one is still open.
    type Seen = (usize, bool);

    let mut fields: BTreeMap<&str, Seen> = BTreeMap::new();
    for (path, value) in values {
        if matches!(value, Indexed::Object(_)) {
            fields.insert(path, (0, false));
        }
    }
    let mut found: BTreeMap<&str, (&str, InObjects)> = BTreeMap::new();
    if fields.is_empty() {
        return BTreeMap::new();
    }
    for (path, value) in values {
        match value {
            Indexed::Object(side) => {
                if let Some((count, is_open)) = fields.get_mut(path.as_str()) {
                    *is_open = *side == Side::Start;
                    *count += usize::from(*is_open);
                }
            }
            Indexed::Text(..) => {
                let mut around = fields.iter().filter(|(field, _)| is_under(path, field));
                // Of objects in objects, the query reads `_source`.
                let (Some((field, (count, is_open))), None) = (around.next(), around.next()) else {
                    continue;
                };
                let (_, objects) = found.entry(path).or_insert((field, InObjects::default()));
                // A value that a dotted name gives is in no object.
                objects.is_mixed |= !is_open;
                objects.of.push(count.saturating_sub(1));
            }
            _ => {}
        }
    }
    found
        .into_iter()
        .map(|(path, (field, mut objects))| {
            objects.told = vec![[0; 2]; fields[field].0];
            objects.is_mixed |= objects.told.len() > MOST_OBJECTS;
            (path, objects)
        })
        .collect()
}

impl InObjects {
    /// Leaves out where the objects are.
    pub fn give_up(&mut self) {
        self.is_mixed = true;
    }

    /// Adds a word at `position`, of the text at `value`, that counts `length` words.
    pub fn add(&mut self, value: usize, position: u32, length: u32) {
        let object = self.of.get(value).copied();
        let Some((object, [places, lengths])) =
            object.and_then(|object| Some((object, self.told.get_mut(object)?)))
        else {
            return;
        };
        if object != self.at {
            (self.at, self.start) = (object, self.end);
        }
        self.is_mixed |= position < self.start;
        self.end = self.end.max(position.saturating_add(1));
        *places = self.end - self.start;
        *lengths += length;
    }

    /// The two lists of numbers, one for each object; `None` when positions cannot tell them apart.
    pub fn told(self) -> Option<[OwnedValue; 2]> {
        let list = |which: usize| {
            let numbers = self
                .told
                .iter()
                .map(|told| OwnedValue::I64(told[which].into()));
            OwnedValue::Array(numbers.collect())
        };
        (!self.is_mixed).then(|| [list(0), list(1)])
    }
}
