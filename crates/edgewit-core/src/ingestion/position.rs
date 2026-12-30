//! How far a shard has read its partition, kept in `ingestion.json` beside its write-ahead log.

use std::{io, path::Path};

use serde::{Deserialize, Serialize};

/// The file a shard keeps its position in.
const FILE: &str = "ingestion.json";

/// What OpenSearch shows for a place in a Kinesis stream at which there is no record yet.
const NO_RECORD: &str = "non-existing-sequence-number";

/// What a shard reads next of its partition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Next {
    /// The message with this offset, in Kafka. The others are places in Kinesis, whose sequence numbers have gaps and up to
    /// 129 digits.
    Offset(i64),
    /// The oldest record that is there.
    Oldest,
    /// The first record at or after this time, in milliseconds since 1970.
    Since(i64),
    /// The record with this sequence number.
    At(String),
    /// The one after the record with this sequence number.
    After(String),
}

/// Where a shard is in its partition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub next: Next,
    /// The number of the last message that was taken, which `_state` shows; that to start at before any was.
    pub last: String,
    /// The name of the partition, where it has one. Its place among the others changes when they are split or merged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// The time of [`super::Resumed`] whose place it went to.
    #[serde(default)]
    pub resumed: u64,
}

impl Position {
    /// Before `next`, which is to be the first message.
    #[must_use]
    pub fn before(next: Next) -> Self {
        let last = match &next {
            Next::Offset(offset) => offset.to_string(),
            Next::At(number) | Next::After(number) => number.clone(),
            Next::Oldest | Next::Since(_) => NO_RECORD.to_owned(),
        };
        Self {
            next,
            last,
            part: None,
            resumed: 0,
        }
    }

    /// The position that the shard in `dir` was at; `None` before the first.
    ///
    /// # Errors
    ///
    /// The file exists but cannot be read.
    pub fn load(dir: &Path) -> io::Result<Option<Self>> {
        match crate::atomic_file::read(&dir.join(FILE)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// Keeps the position for the shard in `dir`.
    ///
    /// # Errors
    ///
    /// The file cannot be written.
    pub fn save(&self, dir: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec(self).map_err(io::Error::other)?;
        crate::atomic_file::write(dir, FILE, &bytes)
    }
}

#[cfg(test)]
mod tests;
