//! The live state of a long request (`_reindex`, `_delete_by_query`, `_update_by_query`): its counters so far, which
//! the tasks API shows as the task's `status`, whether it was asked to stop, which it checks between batches, and how
//! long it waits between them (ADR 0396).
//! <https://docs.opensearch.org/3.10/api-reference/tasks/>

mod pace;

use std::sync::{
    Mutex, PoisonError,
    atomic::{AtomicBool, Ordering},
};

pub use pace::{Pace, Rate, Throttle};

/// A request's counters, as a task's `status` reports them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Status {
    pub total: u64,
    pub created: u64,
    pub updated: u64,
    pub deleted: u64,
    pub batches: u64,
    pub version_conflicts: u64,
    pub noops: u64,
}

/// What a running request shares with whoever watches it.
#[derive(Debug, Default)]
pub struct Progress {
    cancelled: AtomicBool,
    status: Mutex<Status>,
    pace: Pace,
}

impl Progress {
    /// Asks the request to stop before its next batch, and ends a wait for it.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        self.pace.set(Rate::UNLIMITED);
    }

    /// The wait between batches.
    #[must_use]
    pub fn pace(&self) -> &Pace {
        &self.pace
    }

    /// Whether the request was asked to stop.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// Sets the counters.
    pub fn set(&self, status: Status) {
        *self.status.lock().unwrap_or_else(PoisonError::into_inner) = status;
    }

    /// The counters so far.
    #[must_use]
    pub fn status(&self) -> Status {
        *self.status.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests;
