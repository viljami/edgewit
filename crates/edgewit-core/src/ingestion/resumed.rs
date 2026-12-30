//! What `_resume` told the readers of an index. It is part of the index, so that every node knows it, also the one that
//! takes a shard over (ADR 0491).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::settings::ingestion::Start;

/// How often an index was resumed, and where its shards were to go on from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resumed {
    pub times: u64,
    /// By shard: at which time it was last told a place, and which.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    places: BTreeMap<u32, (u64, Start)>,
}

impl Resumed {
    #[must_use]
    pub fn is_never(&self) -> bool {
        self.times == 0
    }

    /// Counts one more time, at which the shards in `places` are to go on from there.
    pub fn again(&mut self, places: &BTreeMap<u32, Start>) {
        self.times += 1;
        for (&number, start) in places {
            self.places.insert(number, (self.times, start.clone()));
        }
    }

    /// Where shard `number` is to go, and the time it was told so, when it last went where it was told at the time `done`.
    #[must_use]
    pub fn place(&self, number: u32, done: u64) -> Option<(u64, Start)> {
        self.places
            .get(&number)
            .filter(|(told, _)| *told > done)
            .cloned()
    }
}

#[cfg(test)]
mod tests;
