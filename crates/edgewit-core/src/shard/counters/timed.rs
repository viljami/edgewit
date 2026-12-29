//! One kind of work of a shard: how often it was done, how long it took, and how many are at it now.

use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

/// Counts one kind of work.
#[derive(Debug, Default)]
pub struct Timed {
    current: AtomicU64,
    total: AtomicU64,
    nanos: AtomicU64,
}

/// A copy of the counts, the time in milliseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Times {
    pub current: u64,
    pub total: u64,
    pub millis: u64,
}

impl Timed {
    /// Counts `count` that took `took` together.
    pub fn add(&self, count: u64, took: Duration) {
        let nanos = u64::try_from(took.as_nanos()).unwrap_or(u64::MAX);
        self.total.fetch_add(count, Ordering::Relaxed);
        self.nanos.fetch_add(nanos, Ordering::Relaxed);
    }

    /// Counts one that begins now, and that is over when the answer is dropped.
    pub fn begin(&self) -> Running<'_> {
        self.open();
        Running {
            of: self,
            since: Instant::now(),
        }
    }

    /// One more is at it. [`Timed::close`] must follow.
    pub fn open(&self) {
        self.current.fetch_add(1, Ordering::Relaxed);
    }

    /// One that was at it is done, after `took`.
    pub fn close(&self, took: Duration) {
        self.current.fetch_sub(1, Ordering::Relaxed);
        self.add(1, took);
    }

    #[must_use]
    pub fn times(&self) -> Times {
        let nanos = self.nanos.load(Ordering::Relaxed);
        Times {
            current: self.current.load(Ordering::Relaxed),
            total: self.total.load(Ordering::Relaxed),
            millis: nanos / 1_000_000,
        }
    }
}

/// Work that goes on.
#[derive(Debug)]
pub struct Running<'a> {
    of: &'a Timed,
    since: Instant,
}

impl Running<'_> {
    /// Ends it: the time that it took.
    #[must_use]
    pub fn end(self) -> Duration {
        self.since.elapsed()
    }

    /// Ends it without counting it as done.
    pub fn forget(self) {
        self.of.current.fetch_sub(1, Ordering::Relaxed);
        std::mem::forget(self);
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.of.close(self.since.elapsed());
    }
}

#[cfg(test)]
mod tests;
