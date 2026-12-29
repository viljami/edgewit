//! How many large shards a node sends and takes at once, and how fast it sends them (ADR 0468).

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use edgewit_core::{pace::Pace, units};

use crate::cluster_settings::Store;

/// How many copies a node sends, and takes, at once, where the two settings after it do not say it.
pub const AT_ONCE: &str = "cluster.routing.allocation.node_concurrent_recoveries";
pub const TAKEN: &str = "cluster.routing.allocation.node_concurrent_incoming_recoveries";
pub const SENT: &str = "cluster.routing.allocation.node_concurrent_outgoing_recoveries";
/// How many bytes a node sends in a second.
pub const RATE: &str = "indices.recovery.max_bytes_per_sec";

/// The settings' defaults, as OpenSearch has them.
const COPIES: usize = 2;
const BYTES: u64 = 40 * 1024 * 1024;

/// How long a copy that gets no more parts still counts: its primary may be gone.
const LOST: Duration = Duration::from_secs(60);

/// What a node answers that takes as many copies as it may.
pub const BUSY: &str = "this node takes as many copies as it may";

/// How many copies the setting `name` lets a node work on at once.
pub fn copies(settings: &Store, name: &str) -> usize {
    settings.value(name).parse().unwrap_or(COPIES)
}

/// How many bytes a node may send in a second, 0 for no limit.
fn rate(settings: &Store) -> u64 {
    units::byte_size(RATE, &settings.value(RATE)).map_or(BYTES, |rate| rate.try_into().unwrap_or(0))
}

/// The most bytes a part has: what may be sent in a second, but no more than `most`.
pub fn part_bytes(settings: &Store, most: usize) -> usize {
    /// A slow copy still makes some way with each request.
    const LEAST: usize = 64 * 1024;
    match rate(settings) {
        0 => most,
        rate => usize::try_from(rate).unwrap_or(most).clamp(LEAST, most),
    }
}

/// Waits until the node may send `bytes` more, after what it sent at `pace` before.
pub fn wait_to_send(pace: &Pace, settings: &Store, bytes: usize) {
    pace.wait(bytes, rate(settings));
}

/// The copies this node is taking that come in more than one part, with when the last part came.
#[derive(Debug, Default)]
pub struct Taking(Mutex<HashMap<(String, u32), Instant>>);

impl Taking {
    /// Whether this node may begin to take a copy of shard `shard` of `uuid`, or takes one already,
    /// when it may take `most` at once.
    pub fn has_room(&self, uuid: &str, shard: u32, most: usize) -> bool {
        let mut taking = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        taking.retain(|_, since| since.elapsed() < LOST);
        taking.len() < most || taking.contains_key(&(uuid.to_owned(), shard))
    }

    /// A part of the copy of shard `shard` of `uuid` came, perhaps the last one.
    pub fn took(&self, uuid: &str, shard: u32, is_last: bool) {
        let mut taking = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (uuid.to_owned(), shard);
        if is_last {
            taking.remove(&key);
        } else {
            taking.insert(key, Instant::now());
        }
    }
}

#[cfg(test)]
mod tests;
