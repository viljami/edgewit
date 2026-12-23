//! What a shard's uploads and downloads did since it was opened (ADR 0142), for `_remotestore/stats`.

use std::{
    collections::VecDeque,
    time::{Duration, SystemTime},
};

use serde::{Deserialize, Serialize};

use crate::remote::download::Brought;

/// How many of the last transfers an average is of, OpenSearch's default.
const WINDOW: usize = 20;

/// The transfers of one kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stats {
    pub started: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub started_bytes: u64,
    pub succeeded_bytes: u64,
    pub failed_bytes: u64,
    pub failed_in_a_row: u32,
    pub last_bytes: u64,
    /// How long the ones that ended well took together.
    pub took: Duration,
    /// When the last one ended well.
    pub last_success: Option<SystemTime>,
    /// The bytes of the last ones that ended well, and the milliseconds they took.
    pub recent: VecDeque<(u64, u64)>,
}

/// What the averages of a kind's last transfers are.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Averages {
    pub bytes: f64,
    pub ms: f64,
    pub bytes_per_sec: f64,
}

impl Stats {
    pub(super) fn succeeded(&mut self, bytes: u64, took: Duration) {
        self.started += 1;
        self.started_bytes += bytes;
        self.succeeded += 1;
        self.succeeded_bytes += bytes;
        self.failed_in_a_row = 0;
        self.last_bytes = bytes;
        self.took += took;
        self.last_success = Some(SystemTime::now());
        if self.recent.len() == WINDOW {
            self.recent.pop_front();
        }
        let ms = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
        self.recent.push_back((bytes, ms));
    }

    pub(super) fn failed(&mut self, bytes: u64) {
        self.started += 1;
        self.started_bytes += bytes;
        self.failed += 1;
        self.failed_bytes += bytes;
        self.failed_in_a_row = self.failed_in_a_row.saturating_add(1);
    }

    /// The averages of the last [`WINDOW`] transfers that ended well; a transfer within a millisecond has speed 0, as
    /// in OpenSearch.
    #[must_use]
    pub fn averages(&self) -> Averages {
        let average = |of: fn(&(u64, u64)) -> f64| {
            let sum: f64 = self.recent.iter().map(of).sum();
            sum / as_f64(self.recent.len().max(1) as u64)
        };
        Averages {
            bytes: average(|(bytes, _)| as_f64(*bytes)),
            ms: average(|(_, ms)| as_f64(*ms)),
            bytes_per_sec: average(|(bytes, ms)| match ms {
                0 => 0.0,
                ms => as_f64(*bytes) * 1000.0 / as_f64(*ms),
            }),
        }
    }
}

/// `number` as a float, exact up to 2^32 and as near as an average needs beyond.
fn as_f64(number: u64) -> f64 {
    let (high, low) = (number >> 32, number & u64::from(u32::MAX));
    let part = |part: u64| f64::from(u32::try_from(part).unwrap_or(u32::MAX));
    part(high).mul_add(4_294_967_296.0, part(low))
}

/// How far the last uploaded commit is behind the shard's own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lag {
    /// When the shard last committed, and when it made the commit that was uploaded last.
    pub committed: Option<SystemTime>,
    pub uploaded: Option<SystemTime>,
    /// The commits after that one.
    pub commits: u64,
    /// The bytes of the files that are still to upload.
    pub bytes: u64,
}

/// A shard's uploads and downloads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupStats {
    pub commits: Stats,
    pub records: Stats,
    pub lag: Lag,
    /// How the shard was brought back from its repositories when it was opened, its commit and its records.
    pub brought: Option<(Stats, Stats)>,
}

/// The download `brought` as transfers.
pub(super) fn of_download(brought: &Brought) -> (Stats, Stats) {
    let (mut commit, mut records) = (Stats::default(), Stats::default());
    commit.succeeded(brought.bytes, brought.commit_took);
    records.succeeded(brought.record_bytes, brought.records_took);
    (commit, records)
}

#[cfg(test)]
mod tests;
