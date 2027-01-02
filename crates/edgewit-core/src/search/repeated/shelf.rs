//! Where the answers of all shards are kept, together in as many bytes as the node may use for them. The one that was not
//! asked for the longest goes first.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc, LazyLock, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use tantivy::{Opstamp, Score, index::SegmentId};

use crate::{aggs::plan::Plan, mapping::Mappings, search::collect::Hit, settings::IndexSettings};

/// The segments that a search reads, each with the last deletes in it.
pub type Segments = BTreeMap<SegmentId, Option<Opstamp>>;

/// What a request asks a shard, and what of.
#[derive(Debug)]
pub struct Place {
    pub text: String,
    pub segments: Segments,
    pub mappings: Arc<Mappings>,
}

/// What a shard found.
#[derive(Debug)]
pub struct Kept {
    pub hits: Vec<Hit>,
    pub total: u64,
    pub max_score: Option<Score>,
    pub stopped: bool,
    pub states: Option<States>,
}

/// Its aggregations.
#[derive(Debug)]
pub struct States {
    pub plans: Vec<Plan>,
    /// As nodes send them to each other.
    pub states: Vec<u8>,
}

impl Kept {
    /// Its bytes, and those of a request of `text` bytes, whose plans are about as large as it is.
    fn bytes(&self, text: usize) -> u64 {
        let keys = self.hits.iter().map(|hit| size_of_val(&*hit.keys));
        let hits = size_of_val(&*self.hits) + keys.sum::<usize>();
        let states = self
            .states
            .as_ref()
            .map_or(0, |of| of.states.len() + size_of_val(&*of.plans) + text);
        (size_of::<Entry>() + text + hits + states) as u64
    }
}

/// What a shard has here since it was opened.
#[derive(Debug, Default)]
struct Tally {
    hits: AtomicU64,
    misses: AtomicU64,
    evictions: AtomicU64,
    bytes: AtomicU64,
}

/// A copy of it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub hits: u64,
    pub misses: u64,
    /// How many answers went to make room for others.
    pub evictions: u64,
    pub bytes: u64,
}

/// The answers of one shard.
#[derive(Debug)]
pub struct Shelf {
    /// Which shard it is, among all that were opened.
    shard: u64,
    tally: Arc<Tally>,
    /// The settings that its answers were found with, and how often they changed.
    settings: Mutex<(u64, Option<IndexSettings>)>,
}

type Key = (u64, Arc<str>);

#[derive(Debug)]
struct Entry {
    segments: Segments,
    mappings: Arc<Mappings>,
    kept: Arc<Kept>,
    bytes: u64,
    /// When it was asked for last, by the count of what was asked for.
    asked: u64,
    tally: Arc<Tally>,
}

#[derive(Debug, Default)]
struct All {
    entries: HashMap<Key, Entry>,
    /// The entries by when they were asked for last.
    order: BTreeMap<u64, Key>,
    bytes: u64,
    asked: u64,
}

static ALL: LazyLock<Mutex<All>> = LazyLock::new(Mutex::default);

/// How many answers are kept, for all shards together.
#[must_use]
pub fn kept() -> usize {
    all().entries.len()
}

/// The most bytes of all together.
static LIMIT: AtomicU64 = AtomicU64::new(10 << 20);

fn all() -> MutexGuard<'static, All> {
    ALL.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Sets how many bytes all answers may take together.
pub fn set_limit(bytes: u64) {
    LIMIT.store(bytes, Ordering::Relaxed);
}

/// Forgets every answer.
pub fn clear() {
    all().forget(|_| true);
}

impl All {
    /// Forgets the entries of the shards that `goes` says.
    fn forget(&mut self, goes: impl Fn(u64) -> bool) {
        let gone = self.entries.keys().filter(|(shard, _)| goes(*shard));
        let gone: Vec<Key> = gone.cloned().collect();
        for key in gone {
            self.remove(&key);
        }
    }

    fn remove(&mut self, key: &Key) -> Option<Entry> {
        let entry = self.entries.remove(key)?;
        self.order.remove(&entry.asked);
        self.bytes -= entry.bytes;
        entry.tally.bytes.fetch_sub(entry.bytes, Ordering::Relaxed);
        Some(entry)
    }

    /// The next place in the order.
    fn next(&mut self) -> u64 {
        self.asked += 1;
        self.asked
    }

    /// Makes `key` the one asked for last, and answers what is kept if it was found in `place`.
    fn get(&mut self, key: &Key, place: &Place) -> Option<Arc<Kept>> {
        let asked = self.next();
        let entry = self.entries.get_mut(key)?;
        let is_same =
            entry.segments == place.segments && Arc::ptr_eq(&entry.mappings, &place.mappings);
        if !is_same {
            return None;
        }
        let key = self.order.remove(&entry.asked)?;
        self.order.insert(asked, key);
        entry.asked = asked;
        Some(Arc::clone(&entry.kept))
    }

    /// Adds `entry`, in place of the one that `key` had, and lets go of the oldest until all have `limit` bytes at most.
    fn put(&mut self, key: Key, mut entry: Entry, limit: u64) {
        self.remove(&key);
        entry.asked = self.next();
        self.bytes += entry.bytes;
        entry.tally.bytes.fetch_add(entry.bytes, Ordering::Relaxed);
        self.order.insert(entry.asked, key.clone());
        self.entries.insert(key, entry);
        while self.bytes > limit
            && let Some((_, oldest)) = self.order.first_key_value()
        {
            let oldest = oldest.clone();
            if let Some(gone) = self.remove(&oldest) {
                gone.tally.evictions.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

impl Default for Shelf {
    fn default() -> Self {
        static OPENED: AtomicU64 = AtomicU64::new(0);
        Self {
            shard: OPENED.fetch_add(1, Ordering::Relaxed),
            tally: Arc::default(),
            settings: Mutex::default(),
        }
    }
}

impl Shelf {
    fn key(&self, text: &str) -> Key {
        (self.shard, Arc::from(text))
    }

    /// Which settings of the shard's index `settings` are, by a number that no others had here. Answers found with others go.
    #[must_use]
    pub fn settings(&self, settings: &IndexSettings) -> u64 {
        let mut known = self.settings.lock().unwrap_or_else(PoisonError::into_inner);
        if known.1.as_ref() != Some(settings) {
            *known = (known.0 + 1, Some(settings.clone()));
            self.clear();
        }
        known.0
    }

    /// What is kept for `place`, which counts as a hit.
    #[must_use]
    pub fn get(&self, place: &Place) -> Option<Arc<Kept>> {
        let kept = all().get(&self.key(&place.text), place)?;
        self.tally.hits.fetch_add(1, Ordering::Relaxed);
        Some(kept)
    }

    /// Keeps `kept` for `place`, where nothing was, which counts as a miss.
    pub fn keep(&self, place: Place, kept: Kept) {
        self.tally.misses.fetch_add(1, Ordering::Relaxed);
        let bytes = kept.bytes(place.text.len());
        let limit = LIMIT.load(Ordering::Relaxed);
        if bytes > limit {
            return;
        }
        let entry = Entry {
            segments: place.segments,
            mappings: place.mappings,
            kept: Arc::new(kept),
            bytes,
            asked: 0,
            tally: Arc::clone(&self.tally),
        };
        all().put(self.key(&place.text), entry, limit);
    }

    /// Forgets the answers of the shard.
    pub fn clear(&self) {
        all().forget(|shard| shard == self.shard);
    }

    #[must_use]
    pub fn counts(&self) -> Counts {
        let get = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
        Counts {
            hits: get(&self.tally.hits),
            misses: get(&self.tally.misses),
            evictions: get(&self.tally.evictions),
            bytes: get(&self.tally.bytes),
        }
    }
}

impl Drop for Shelf {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests;
