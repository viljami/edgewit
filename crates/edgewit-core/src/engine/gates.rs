//! Which shards are being opened or removed. Opening a shard takes a while on a slow disk, so it happens outside the
//! lock on the map of open shards: other shards stay in use, and several open at once. An index's gate keeps its files
//! from being opened twice, or opened while they are removed.

use std::{
    hash::{BuildHasher, RandomState},
    sync::{Mutex, MutexGuard, PoisonError},
};

/// More than open at once, so two indices seldom share a gate; sharing one only makes them take turns.
const GATES: usize = 64;

#[derive(Debug)]
pub(super) struct Gates {
    gates: [Mutex<()>; GATES],
    hasher: RandomState,
}

impl Default for Gates {
    fn default() -> Self {
        Self {
            gates: std::array::from_fn(|_| Mutex::default()),
            hasher: RandomState::new(),
        }
    }
}

impl Gates {
    /// Waits until nobody else opens or removes shards of index `uuid`. Taken before the lock on the open shards.
    pub(super) fn of(&self, uuid: &str) -> MutexGuard<'_, ()> {
        let gate = self.hasher.hash_one(uuid) % GATES as u64;
        let gate = usize::try_from(gate).unwrap_or_default();
        self.gates[gate]
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}
