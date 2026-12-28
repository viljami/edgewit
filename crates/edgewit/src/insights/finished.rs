//! The searches that ended lately, kept while somebody follows them (ADR 0413): from the first time that they are asked for until
//! [`super::settings::IDLE`] after the last.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, PoisonError},
};

use super::{record::Record, settings};
use crate::cluster_settings::Store;

/// How many are kept: as many as OpenSearch shows of a node.
const KEPT: usize = 50;

/// For how many milliseconds one is kept.
const RETENTION: u64 = 5 * 60_000;

#[derive(Debug, Default)]
struct Kept {
    /// When they were asked for last.
    asked: Option<u64>,
    /// The latest last, each with the time that it ended.
    records: VecDeque<(u64, Arc<Record>)>,
}

#[derive(Debug, Default)]
pub(super) struct Finished(Mutex<Kept>);

impl Finished {
    fn kept(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether somebody asked for them lately. If not, those that are kept are forgotten.
    pub(super) fn is_followed(&self, store: &Store, now: u64) -> bool {
        let mut kept = self.kept();
        let Some(asked) = kept.asked else {
            return false;
        };
        let is_followed = now.saturating_sub(asked) < settings::idle(store);
        if !is_followed {
            *kept = Kept::default();
        }
        is_followed
    }

    pub(super) fn put(&self, record: Arc<Record>, now: u64) {
        let mut kept = self.kept();
        kept.records.push_back((now, record));
        if kept.records.len() > KEPT {
            kept.records.pop_front();
        }
    }

    /// Those that ended lately, the latest first. From now on they are followed.
    pub(super) fn follow(&self, store: &Store, now: u64) -> Vec<Arc<Record>> {
        self.is_followed(store, now);
        let mut kept = self.kept();
        kept.asked = Some(now);
        kept.records
            .retain(|(ended, _)| now.saturating_sub(*ended) <= RETENTION);
        let records = kept.records.iter().rev();
        records.map(|(_, record)| Arc::clone(record)).collect()
    }
}

#[cfg(test)]
mod tests;
