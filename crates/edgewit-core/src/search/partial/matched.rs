//! A shard's count of its hits, and whether it stopped at `terminate_after`, in the one number an older node sends
//! and reads: the top bit says that it stopped. An older node refuses a search with `terminate_after`, so it never
//! reads that bit.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

const STOPPED: u64 = 1 << 63;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Matched {
    pub count: u64,
    pub stopped: bool,
}

impl Serialize for Matched {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let flag = if self.stopped { STOPPED } else { 0 };
        serializer.serialize_u64(self.count | flag)
    }
}

impl<'de> Deserialize<'de> for Matched {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let sent = u64::deserialize(deserializer)?;
        Ok(Self {
            count: sent & !STOPPED,
            stopped: sent & STOPPED != 0,
        })
    }
}

#[cfg(test)]
mod tests;
