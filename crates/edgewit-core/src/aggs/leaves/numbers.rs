//! Numbers for the values of a `terms` over the segments of a shard.

use std::collections::{BTreeMap, HashMap};

use tantivy::SegmentOrdinal;

use super::{Leaves, NONE};
use crate::{
    aggs::{Agg, finish::Shard, plan::Plan, reader::Reader, values::Key},
    breaker,
    error::IndexError,
};

/// A number for each value that was found on the shard, in the order of their keys.
#[derive(Default)]
pub struct Numbers {
    /// Those of each segment by their slots; [`NONE`] until they are known.
    segments: BTreeMap<SegmentOrdinal, Slots>,
    /// The key of each number; empty when there is one segment, whose slots are the numbers.
    keys: Vec<Key>,
    /// The reader of the only segment.
    only: Option<Reader>,
}

/// The slots that were found in a segment.
#[derive(Default)]
struct Slots {
    few: HashMap<u32, u32>,
    /// By the slots, once so many were found that this is as small.
    every: Vec<Option<u32>>,
    most: u32,
}

/// How many slots there are for one that was found, at most, for all to have a place.
const PART: usize = 8;

impl Slots {
    fn meet(&mut self, slot: u32) {
        self.most = self.most.max(slot);
        if self.every.is_empty() {
            self.few.insert(slot, NONE);
            if self.few.len() * PART > self.most as usize {
                breaker::grew((self.most as usize + 1) * size_of::<Option<u32>>());
                self.every = vec![None; self.most as usize + 1];
                for (slot, number) in self.few.drain() {
                    self.every[slot as usize] = Some(number);
                }
            }
            return;
        }
        if self.every.len() <= slot as usize {
            self.every.resize(slot as usize + 1, None);
        }
        self.every[slot as usize] = Some(NONE);
    }

    /// Those that were found, in order.
    fn found(&self) -> Vec<u32> {
        let every = (0..).zip(&self.every);
        let every = every.filter_map(|(slot, number)| number.map(|_| slot));
        let mut found: Vec<u32> = self.few.keys().copied().chain(every).collect();
        found.sort_unstable();
        found
    }

    fn number(&mut self, slot: u32) -> Option<&mut u32> {
        match self.every.get_mut(slot as usize) {
            Some(number) => number.as_mut(),
            None => self.few.get_mut(&slot),
        }
    }

    fn of(&self, slot: u32) -> u32 {
        let every = self.every.get(slot as usize).copied().flatten();
        every
            .or_else(|| self.few.get(&slot).copied())
            .unwrap_or(NONE)
    }
}

impl Numbers {
    /// Those of all values in `leaves`, which `agg` counted.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn of_all<'a>(
        (agg, plan): (&Agg, &Plan),
        leaves: impl Iterator<Item = &'a mut Leaves>,
        shard: &Shard<'_>,
    ) -> Result<Self, IndexError> {
        let mut numbers = Self::default();
        let leaves: Vec<&mut Leaves> = leaves.collect();
        let mut segments = leaves.iter().flat_map(|leaves| &leaves.counts);
        if let Some((first, _)) = segments.next()
            && segments.all(|(segment, _)| segment == first)
        {
            numbers.only = open(agg, plan, *first, shard)?;
            return Ok(numbers);
        }
        for leaves in leaves {
            leaves.each(&mut |segment, slot, _| {
                numbers.segments.entry(segment).or_default().meet(slot);
            });
        }
        numbers.settle(agg, plan, shard)?;
        Ok(numbers)
    }

    /// Gives a number to every value that was found.
    fn settle(&mut self, agg: &Agg, plan: &Plan, shard: &Shard<'_>) -> Result<(), IndexError> {
        let mut met: Vec<(Key, SegmentOrdinal, u32)> = Vec::new();
        for (segment, slots) in &self.segments {
            let Some(reader) = open(agg, plan, *segment, shard)? else {
                continue;
            };
            let slots = slots.found();
            breaker::grew(slots.len() * size_of::<(Key, SegmentOrdinal, u32)>());
            met.extend(
                slots
                    .into_iter()
                    .map(|slot| (reader.leaf_key(agg, slot), *segment, slot)),
            );
        }
        // The keys of each segment are in order: this only merges them.
        met.sort_by(|a, b| a.0.cmp(&b.0));
        for (key, segment, slot) in met {
            if self.keys.last() != Some(&key) {
                self.keys.push(key);
            }
            let number = self.segments.get_mut(&segment);
            if let Some(number) = number.and_then(|slots| slots.number(slot)) {
                *number = u32::try_from(self.keys.len() - 1).unwrap_or(NONE);
            }
        }
        Ok(())
    }

    /// The number of the value that has `slot` in `segment`.
    pub fn of(&self, segment: SegmentOrdinal, slot: u32) -> u32 {
        if self.only.is_some() {
            return slot;
        }
        let slots = self.segments.get(&segment);
        slots.map_or(NONE, |slots| slots.of(slot))
    }

    pub fn key(&self, agg: &Agg, number: u32) -> Key {
        match &self.only {
            Some(reader) => reader.leaf_key(agg, number),
            None => self.keys[number as usize].clone(),
        }
    }

    /// How many documents of `leaves` have each value, in the order of their numbers.
    pub fn counts(&self, leaves: &mut Leaves) -> Vec<(u32, u64)> {
        let mut found: Vec<(u32, u64)> = Vec::new();
        leaves.each(&mut |segment, slot, count| found.push((self.of(segment, slot), count)));
        if !found.is_sorted_by_key(|(number, _)| number) {
            found.sort_unstable_by_key(|(number, _)| *number);
        }
        found.dedup_by(|next, kept| {
            let is_same = next.0 == kept.0;
            if is_same {
                kept.1 += next.1;
            }
            is_same
        });
        found
    }
}

/// The reader of `agg` alone in `segment`.
///
/// # Errors
///
/// Any tantivy failure.
pub fn open(
    agg: &Agg,
    plan: &Plan,
    segment: SegmentOrdinal,
    shard: &Shard<'_>,
) -> Result<Option<Reader>, IndexError> {
    let bare = Agg {
        subs: Vec::new(),
        ..agg.clone()
    };
    let reader = shard.ctx.searcher.segment_reader(segment);
    let opened = Reader::open(&[bare], std::slice::from_ref(plan), reader, segment, false);
    let mut opened = opened.map_err(|err| IndexError::from(std::io::Error::other(err)))?;
    Ok(opened.pop())
}
