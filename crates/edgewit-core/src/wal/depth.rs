//! What a log holds, for statistics: they do not wait for the lock that a write or a commit holds.

use std::{
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

use super::Record;

/// The operations that no commit covers yet.
#[derive(Debug)]
pub struct Depth {
    ops: AtomicU64,
    bytes: AtomicU64,
    /// The number after the newest operation's.
    next: AtomicU64,
    /// When it was cut last.
    cut: Mutex<Instant>,
}

/// A copy of it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Held {
    pub ops: u64,
    pub bytes: u64,
    /// The `_seq_no` of the next operation.
    pub next_seq_no: u64,
    /// How long ago the oldest part was begun, in milliseconds.
    pub age_ms: u64,
}

impl Default for Depth {
    fn default() -> Self {
        Self {
            ops: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            next: AtomicU64::new(0),
            cut: Mutex::new(Instant::now()),
        }
    }
}

impl Depth {
    /// The log is `bytes` long and holds `records` only.
    pub(super) fn is_now(&self, records: &[Record], bytes: u64) {
        self.ops.store(0, Ordering::Relaxed);
        self.grows(records, bytes);
        *self.cut.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }

    /// The log has `records` too, and is `bytes` long.
    pub(super) fn grows(&self, records: &[Record], bytes: u64) {
        self.ops.fetch_add(records.len() as u64, Ordering::Relaxed);
        self.bytes.store(bytes, Ordering::Relaxed);
        if let Some(newest) = records.iter().map(|record| record.seq_no).max() {
            self.begins(newest + 1);
        }
    }

    /// No operation from now on has a number below `next_seq_no`.
    pub fn begins(&self, next_seq_no: u64) {
        self.next.fetch_max(next_seq_no, Ordering::Relaxed);
    }

    #[must_use]
    pub fn held(&self) -> Held {
        let age = self
            .cut
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .elapsed();
        Held {
            ops: self.ops.load(Ordering::Relaxed),
            bytes: self.bytes.load(Ordering::Relaxed),
            next_seq_no: self.next.load(Ordering::Relaxed),
            age_ms: u64::try_from(age.as_millis()).unwrap_or(u64::MAX),
        }
    }
}
