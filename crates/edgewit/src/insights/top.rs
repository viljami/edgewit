//! The top searches by one metric, in this window of time and the one before.

use std::sync::Arc;

use super::{
    record::{Metric, Record},
    settings::Limits,
};

#[derive(Debug, Default)]
pub(super) struct Top {
    /// The milliseconds of a window, and when this one started.
    window: u64,
    start: u64,
    /// The highest first.
    current: Vec<Arc<Record>>,
    before: Vec<Arc<Record>>,
}

impl Top {
    /// Goes on to the window that `now` is in. Other windows start from nothing, and so does a metric that was off.
    pub(super) fn turn(&mut self, limits: &Limits, now: u64) {
        if !limits.enabled || self.window != limits.window {
            *self = Self {
                window: limits.window,
                ..Self::default()
            };
        }
        let start = now - now % self.window.max(1);
        if start <= self.start {
            return;
        }
        let ended = std::mem::take(&mut self.current);
        self.before = if self.start + self.window == start {
            ended
        } else {
            Vec::new()
        };
        self.start = start;
    }

    /// Whether a search with `value` is among the top ones.
    pub(super) fn takes(&self, limits: &Limits, metric: Metric, value: u64) -> bool {
        let last = limits
            .size
            .checked_sub(1)
            .and_then(|at| self.current.get(at));
        limits.enabled && last.is_none_or(|last| value > last.cost.of(metric))
    }

    /// Adds `record`, and keeps the `size` highest.
    pub(super) fn put(&mut self, metric: Metric, record: Arc<Record>, size: usize) {
        let value = record.cost.of(metric);
        let at = self
            .current
            .partition_point(|other| other.cost.of(metric) >= value);
        self.current.insert(at, record);
        self.current.truncate(size);
    }

    /// How many this window has.
    pub(super) fn len(&self) -> usize {
        self.current.len()
    }

    pub(super) fn all(&self) -> impl Iterator<Item = &Arc<Record>> {
        self.current.iter().chain(&self.before)
    }
}

#[cfg(test)]
mod tests;
