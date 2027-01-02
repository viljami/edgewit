//! Java's maps, which list their keys in the order that Java does: `HashMap` by the hashes of its keys,
//! `LinkedHashMap` by when they came, `TreeMap` by an ordering.

use std::cmp::Ordering;

use crate::{
    fault::{Fault, null, thrown},
    value::{Value, equal, hash},
};

/// Compares two keys of a sorted map.
pub type Compare<'a> = &'a mut dyn FnMut(&Value, &Value) -> Result<Ordering, Fault>;

#[derive(Debug, Clone)]
pub struct Entry {
    hash: u32,
    pub key: Value,
    pub value: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    /// By the hashes of the keys.
    Hashed,
    /// As they came.
    Linked,
    Sorted,
}

#[derive(Debug, Clone)]
pub struct Map {
    kept: Kept,
    /// What a sorted map is sorted by, if it is not the order of the keys themselves.
    pub by: Option<Value>,
    /// The entries as they came, or sorted. What was removed leaves a hole.
    slots: Vec<Option<Entry>>,
    /// Which slots each part of Java's hash table has, as many parts as Java would have.
    parts: Vec<Vec<usize>>,
    len: usize,
}

/// How many parts Java's hash tables start with.
const PARTS: usize = 16;
/// From how many keys in one part Java makes a small table larger, and how small that is.
const CROWDED: (usize, usize) = (9, 64);

/// Where a key is, or where it would be in a sorted map.
enum Place {
    At(usize),
    Before(usize),
}

impl Map {
    #[must_use]
    pub fn new(kept: Kept) -> Self {
        Self {
            kept,
            by: None,
            slots: Vec::new(),
            parts: Vec::new(),
            len: 0,
        }
    }

    /// A map made from `items` others: Java's hash table then starts large enough for them.
    #[must_use]
    pub fn for_items(kept: Kept, items: usize) -> Self {
        let mut map = Self::new(kept);
        let parts = (items * 4).div_ceil(3).next_power_of_two();
        if kept != Kept::Sorted && parts > PARTS {
            map.parts = vec![Vec::new(); parts];
        }
        map
    }

    #[must_use]
    pub fn kept(&self) -> Kept {
        self.kept
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    /// How many bytes the places for its entries take.
    pub(crate) fn places(&self) -> usize {
        self.slots.capacity() * size_of::<Option<Entry>>()
    }

    /// How many bytes the map takes besides its keys and values.
    pub(crate) fn own(&self) -> usize {
        let parts = self.parts.capacity() * size_of::<Vec<usize>>();
        let places: usize = self.parts.iter().map(Vec::capacity).sum();
        let shown = 2 * self.len * size_of::<Value>();
        (self.places() + parts + places * size_of::<usize>()).saturating_sub(shown)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn clear(&mut self) {
        self.slots.clear();
        self.parts.iter_mut().for_each(Vec::clear);
        self.len = 0;
    }

    /// Every entry, in Java's order.
    #[must_use]
    pub fn entries(&self) -> Box<dyn DoubleEndedIterator<Item = &Entry> + '_> {
        if self.kept == Kept::Hashed {
            let slots = self.parts.iter().flatten();
            return Box::new(slots.filter_map(|slot| self.slots[*slot].as_ref()));
        }
        Box::new(self.slots.iter().flatten())
    }

    /// Shows `with` every key and value, and what the map is sorted by.
    pub(crate) fn visit(&mut self, with: &mut dyn FnMut(&mut Value)) {
        for entry in self.slots.iter_mut().flatten() {
            with(&mut entry.key);
            with(&mut entry.value);
        }
        self.by.iter_mut().for_each(with);
    }

    /// Every key, in Java's order.
    #[must_use]
    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &Value> {
        self.entries().map(|entry| &entry.key)
    }

    fn part(&self, hash: u32) -> usize {
        // A table has a power of two of parts, so this is what is left of the hash.
        usize::try_from(hash).unwrap_or(0) & (self.parts.len() - 1)
    }

    fn place(&self, key: &Value, compare: Compare) -> Result<Option<Place>, Fault> {
        if self.kept == Kept::Sorted {
            if key.is_null() && self.by.is_none() {
                return Err(null());
            }
            let (mut from, mut to) = (0, self.slots.len());
            while from < to {
                let middle = from.midpoint(to);
                let Some(entry) = &self.slots[middle] else {
                    break;
                };
                match compare(key, &entry.key)? {
                    Ordering::Equal => return Ok(Some(Place::At(middle))),
                    Ordering::Less => to = middle,
                    Ordering::Greater => from = middle + 1,
                }
            }
            return Ok(Some(Place::Before(from)));
        }
        if self.parts.is_empty() {
            return Ok(None);
        }
        let hash = spread(key);
        let is_key = |slot: &&usize| {
            let entry = self.slots[**slot].as_ref();
            entry.is_some_and(|entry| entry.hash == hash && equal(&entry.key, key))
        };
        let found = self.parts[self.part(hash)].iter().find(is_key);
        Ok(found.map(|slot| Place::At(*slot)))
    }

    /// The value of `key`.
    ///
    /// # Errors
    ///
    /// What `compare` refuses.
    pub fn get(&self, key: &Value, compare: Compare) -> Result<Option<Value>, Fault> {
        Ok(match self.place(key, compare)? {
            Some(Place::At(slot)) => self.slots[slot].as_ref().map(|entry| entry.value.clone()),
            _ => None,
        })
    }

    /// Refuses what has no order of its own.
    fn can_order(&self, key: &Value) -> Result<(), Fault> {
        if !key.is_null() || self.by.is_some() {
            return Ok(());
        }
        let what = r#"Cannot invoke "java.lang.Comparable.compareTo(Object)""#;
        let why = format!(r#"{what} because "k1" is null"#);
        Err(thrown("NullPointerException", why))
    }

    /// Where `key` stands in a sorted map, and whether it is there.
    ///
    /// # Errors
    ///
    /// What `compare` refuses.
    pub fn rank(&self, key: &Value, compare: Compare) -> Result<(usize, bool), Fault> {
        self.can_order(key)?;
        Ok(match self.place(key, compare)? {
            Some(Place::At(slot)) => (slot, true),
            Some(Place::Before(slot)) => (slot, false),
            None => (0, false),
        })
    }

    /// Keeps `value` under `key`, and gives what was there.
    ///
    /// # Errors
    ///
    /// What `compare` refuses.
    pub fn put(
        &mut self,
        key: Value,
        value: Value,
        compare: Compare,
    ) -> Result<Option<Value>, Fault> {
        if self.kept == Kept::Sorted && self.is_empty() {
            // Java compares a first key with itself, to see that it can be compared.
            self.can_order(&key)?;
            compare(&key, &key)?;
        }
        let place = self.place(&key, compare)?;
        if let Some(Place::At(slot)) = place {
            let entry = self.slots[slot].as_mut();
            return Ok(entry.map(|entry| std::mem::replace(&mut entry.value, value)));
        }
        let hash = spread(&key);
        let entry = Some(Entry { hash, key, value });
        self.len += 1;
        if let Some(Place::Before(slot)) = place {
            self.slots.insert(slot, entry);
            return Ok(None);
        }
        self.slots.push(entry);
        if self.parts.is_empty() {
            self.parts = vec![Vec::new(); PARTS];
        }
        let part = self.part(hash);
        self.parts[part].push(self.slots.len() - 1);
        let is_crowded = self.parts[part].len() >= CROWDED.0 && self.parts.len() < CROWDED.1;
        if is_crowded {
            self.grow();
        }
        if self.len * 4 > self.parts.len() * 3 {
            self.grow();
        }
        Ok(None)
    }

    /// Doubles the table. Keys of a part stay in their order.
    fn grow(&mut self) {
        let old = std::mem::take(&mut self.parts);
        self.parts = vec![Vec::new(); old.len() * 2];
        for slot in old.into_iter().flatten() {
            if let Some(entry) = &self.slots[slot] {
                let part = self.part(entry.hash);
                self.parts[part].push(slot);
            }
        }
    }

    /// Takes `key` out, and gives its value.
    ///
    /// # Errors
    ///
    /// What `compare` refuses.
    pub fn remove(&mut self, key: &Value, compare: Compare) -> Result<Option<Value>, Fault> {
        let Some(Place::At(slot)) = self.place(key, compare)? else {
            return Ok(None);
        };
        self.len -= 1;
        if self.kept == Kept::Sorted {
            return Ok(self.slots.remove(slot).map(|entry| entry.value));
        }
        let Some(entry) = self.slots[slot].take() else {
            return Ok(None);
        };
        let part = self.part(entry.hash);
        self.parts[part].retain(|other| *other != slot);
        if self.slots.len() > PARTS && self.len * 2 < self.slots.len() {
            self.close_holes();
        }
        Ok(Some(entry.value))
    }

    fn close_holes(&mut self) {
        let mut moved = vec![0; self.slots.len()];
        let mut next = 0;
        for (slot, entry) in self.slots.iter().enumerate() {
            moved[slot] = next;
            next += usize::from(entry.is_some());
        }
        self.slots.retain(Option::is_some);
        for slot in self.parts.iter_mut().flatten() {
            *slot = moved[*slot];
        }
    }
}

/// The hash of a key as Java's tables use it.
fn spread(key: &Value) -> u32 {
    let hash = hash(key).cast_unsigned();
    hash ^ (hash >> 16)
}
