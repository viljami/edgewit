//! Who runs a search now, counted for each of those who share a limit.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// How long a search of another node counts after that node last said that it still runs: it may be gone.
pub const LEASE: Duration = Duration::from_secs(60);

/// The searches that run, by what they are counted under. Each has a number, and a time when it ends to count.
#[derive(Debug, Default)]
pub struct Permits {
    running: HashMap<String, HashMap<u64, Option<Instant>>>,
    last: u64,
}

impl Permits {
    /// Counts a search under `key`, until `until` if there is such a time, unless `limit` run at `now` already: its number.
    pub fn take(
        &mut self,
        key: &str,
        limit: u32,
        now: Instant,
        until: Option<Instant>,
    ) -> Option<u64> {
        if let Some(running) = self.running.get_mut(key)
            && u32::try_from(running.len()).is_ok_and(|count| count >= limit)
        {
            running.retain(|_, until| until.is_none_or(|until| until > now));
        }
        let running = self.running.get(key).map_or(0, HashMap::len);
        if u32::try_from(running).map_or(true, |running| running >= limit) {
            return None;
        }
        self.last += 1;
        let running = self.running.entry(key.to_owned()).or_default();
        running.insert(self.last, until);
        Some(self.last)
    }

    /// The search `number` under `key` still runs, and counts until `until`.
    pub fn renew(&mut self, key: &str, number: u64, until: Instant) {
        let found = self.running.get_mut(key);
        if let Some(held) = found.and_then(|running| running.get_mut(&number)) {
            *held = Some(until);
        }
    }

    /// The search `number` under `key` is done.
    pub fn give(&mut self, key: &str, number: u64) {
        if let Some(running) = self.running.get_mut(key) {
            running.remove(&number);
            if running.is_empty() {
                self.running.remove(key);
            }
        }
    }
}

#[cfg(test)]
mod tests;
