//! What a node counted of one group since it started.

use std::sync::{Mutex, MutexGuard, PoisonError};

use edgewit_workload::limits::Resource;
use serde::{Deserialize, Serialize};

/// The counts of one resource.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Used {
    /// The share of the node that the running searches used at the last look.
    pub current_usage: f64,
    pub cancellations: u64,
    pub rejections: u64,
}

/// The counts of one group, as the API shows them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Counts {
    pub total_completions: u64,
    pub total_rejections: u64,
    pub total_cancellations: u64,
    pub total_throttled: u64,
    pub total_would_throttle: u64,
    pub cpu: Used,
    pub memory: Used,
}

impl Counts {
    pub(super) fn of(&mut self, resource: Resource) -> &mut Used {
        match resource {
            Resource::Cpu => &mut self.cpu,
            Resource::Memory | Resource::NativeMemory => &mut self.memory,
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct Tally(Mutex<Counts>);

impl Tally {
    pub(super) fn counts(&self) -> MutexGuard<'_, Counts> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One search, or a node's part of one, is done.
    pub(super) fn completed(&self) {
        self.counts().total_completions += 1;
    }
}
