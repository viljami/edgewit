//! Which replicas a node brings up to date now, and which wait (ADR 0468).

use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use tokio::sync::Notify;

/// How long a node that takes as many copies as it may is not asked again.
const PAUSE: Duration = Duration::from_secs(1);

/// A shard of an index, by the index's uuid, and the node of its copy.
pub type Key = (String, u32, String);

#[derive(Debug, Default)]
struct Under {
    /// The copies being compared or brought up to date.
    way: HashSet<Key>,
    /// Those among them of large shards.
    large: HashSet<Key>,
    /// Until when a node has no room for another copy.
    full: HashMap<String, Instant>,
}

/// The copies this node, which holds their primaries, is working on.
#[derive(Debug, Default)]
pub struct Queue {
    under: Mutex<Under>,
    /// Told when one is done, so the next may start.
    freed: Notify,
}

impl Queue {
    fn lock(&self) -> MutexGuard<'_, Under> {
        self.under.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether work on `key` may start now, which it then has. At most `most` copies of large shards are worked on at
    /// once.
    pub fn start(&self, key: &Key, is_large: bool, most: usize) -> bool {
        let mut under = self.lock();
        let is_full = under
            .full
            .get(&key.2)
            .is_some_and(|until| *until > Instant::now());
        if under.way.contains(key) || is_large && (is_full || under.large.len() >= most) {
            return false;
        }
        if is_large {
            under.large.insert(key.clone());
        }
        under.way.insert(key.clone())
    }

    /// Work on `key` ended, perhaps because its node `has_no_room`.
    pub fn end(&self, key: &Key, has_no_room: bool) {
        let mut under = self.lock();
        under.way.remove(key);
        let was_large = under.large.remove(key);
        if has_no_room {
            under.full.insert(key.2.clone(), Instant::now() + PAUSE);
        }
        drop(under);
        if was_large {
            self.freed.notify_one();
        }
    }

    /// Ends when a place became free.
    pub async fn freed(&self) {
        self.freed.notified().await;
    }
}

/// The copies this node sends parts to while writes go on. Writes need not be sent there: a copy under repair refuses
/// them, after waiting for the part it applies.
#[derive(Debug, Default)]
pub struct Sending(Mutex<HashSet<Key>>);

impl Sending {
    fn lock(&self) -> MutexGuard<'_, HashSet<Key>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the copy of shard `shard` of `uuid` on `node` is one.
    pub fn has(&self, uuid: &str, shard: u32, node: &str) -> bool {
        let sending = self.lock();
        !sending.is_empty() && sending.contains(&(uuid.to_owned(), shard, node.to_owned()))
    }

    /// Makes `key` one while `work` runs.
    pub fn during<T>(&self, key: &Key, work: impl FnOnce() -> T) -> T {
        self.lock().insert(key.clone());
        let done = work();
        self.lock().remove(key);
        done
    }
}

#[cfg(test)]
mod tests;
