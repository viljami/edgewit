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
    /// How many groups are counted besides the top ones, if similar searches count together.
    groups: Option<usize>,
    /// The highest first; with groups also those below the top ones.
    current: Vec<Arc<Record>>,
    before: Vec<Arc<Record>>,
    /// Whether [`Self::ended`] gave the last window away.
    is_given: bool,
}

impl Top {
    /// Goes on to the window that `now` is in. Other windows start from nothing, and so does a metric that was off.
    pub(super) fn turn(&mut self, limits: &Limits, now: u64) {
        if !limits.enabled || self.window != limits.window || self.groups != limits.groups {
            *self = Self {
                window: limits.window,
                groups: limits.groups,
                ..Self::default()
            };
        }
        let start = now - now % self.window.max(1);
        if start <= self.start {
            return;
        }
        let mut ended = std::mem::take(&mut self.current);
        ended.truncate(limits.size);
        self.before = if self.start + self.window == start {
            ended
        } else {
            Vec::new()
        };
        self.start = start;
        self.is_given = false;
    }

    /// Whether a search with `value` is among the top ones. Any may be one of a group that is.
    pub(super) fn takes(&self, limits: &Limits, metric: Metric, value: u64) -> bool {
        if limits.groups.is_some() {
            return limits.enabled;
        }
        let last = limits
            .size
            .checked_sub(1)
            .and_then(|at| self.current.get(at));
        limits.enabled && last.is_none_or(|last| value > last.value(metric))
    }

    /// Adds `record` to its group, or as a new one while there is room.
    pub(super) fn put(&mut self, metric: Metric, mut record: Arc<Record>, size: usize) {
        let mut most = size;
        if let Some(groups) = self.groups {
            most += groups;
            let mut known = self.current.iter();
            if let Some(at) = known.position(|known| known.group == record.group) {
                let mut known = self.current.remove(at);
                Arc::make_mut(&mut known).add(&record.cost);
                record = known;
            } else if self.current.len() >= most {
                return;
            } else {
                Arc::make_mut(&mut record).lead();
            }
        }
        let value = record.value(metric);
        let at = self
            .current
            .partition_point(|other| other.value(metric) >= value);
        self.current.insert(at, record);
        self.current.truncate(most);
    }

    /// The top ones of the window that ended, once.
    pub(super) fn ended(&mut self) -> &[Arc<Record>] {
        if std::mem::replace(&mut self.is_given, true) {
            return &[];
        }
        &self.before
    }

    /// How many of the top searches, or of the top groups, this window has, and how many groups in all.
    pub(super) fn sizes(&self, size: usize) -> (usize, usize) {
        let all = self.current.len();
        (all.min(size), self.groups.map_or(0, |_| all))
    }

    /// The top `size` of this window and those of the one before.
    pub(super) fn all(&self, size: usize) -> impl Iterator<Item = &Arc<Record>> {
        self.current.iter().take(size).chain(&self.before)
    }
}

#[cfg(test)]
mod tests;
