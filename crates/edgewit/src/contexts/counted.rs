//! The open scrolls and points in time in the statistics of the shards that they read (ADR 0465).

use std::{sync::Arc, time::Instant};

use edgewit_core::{
    search::Target,
    shard::{Shard, counters::timed::Timed},
};

/// One that is open: its shards count it until it is dropped.
#[derive(Debug)]
pub struct Counted {
    shards: Vec<Arc<Shard>>,
    scroll: bool,
    since: Instant,
}

impl Counted {
    /// Counts a scroll, or else a point in time, at each of `targets`.
    #[must_use]
    pub fn over(targets: &[Target], scroll: bool) -> Self {
        let counted = Self {
            shards: targets.iter().map(|(_, shard)| Arc::clone(shard)).collect(),
            scroll,
            since: Instant::now(),
        };
        counted.counters().for_each(Timed::open);
        counted
    }

    fn counters(&self) -> impl Iterator<Item = &Timed> {
        self.shards.iter().map(|shard| {
            if self.scroll {
                &shard.counters.scrolls
            } else {
                &shard.counters.pits
            }
        })
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        let took = self.since.elapsed();
        self.counters().for_each(|timed| timed.close(took));
    }
}

#[cfg(test)]
mod tests;
