//! `thread_pool.*` (ADR 0125), named as in OpenSearch.

use serde::Deserialize;

use crate::search::pool;

/// `thread_pool.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThreadPool {
    pub search: Search,
}

/// `thread_pool.search.*`.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Search {
    /// How many searches run at once.
    pub size: usize,
    /// How many more may wait; a negative number is no limit.
    pub queue_size: i64,
}

impl Default for Search {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        Self {
            size: pool::default_size(cores),
            queue_size: pool::DEFAULT_QUEUE_SIZE,
        }
    }
}

impl ThreadPool {
    /// The key and reason when a value is refused.
    pub(super) fn check(&self) -> Option<(&'static str, String)> {
        (self.search.size == 0).then(|| (pool::SIZE, "must be at least 1".to_owned()))
    }
}

#[cfg(test)]
mod tests;
