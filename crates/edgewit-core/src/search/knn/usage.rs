//! How often the shards of this node searched vectors, for `GET /_plugins/_knn/stats` (ADR 0401).

use std::sync::atomic::{AtomicU64, Ordering};

use super::{Knn, Limit};

/// Counts of what the shards were asked, by the names that OpenSearch gives them.
#[derive(Debug, Default)]
pub struct Counts {
    nearest: Count,
    distance: Count,
    score: Count,
    scripts: AtomicU64,
    script_errors: AtomicU64,
}

#[derive(Debug, Default)]
struct Count {
    all: AtomicU64,
    filtered: AtomicU64,
}

impl Count {
    const fn new() -> Self {
        Self {
            all: AtomicU64::new(0),
            filtered: AtomicU64::new(0),
        }
    }
}

/// The counts since the node started.
pub static NODE: Counts = Counts {
    nearest: Count::new(),
    distance: Count::new(),
    score: Count::new(),
    scripts: AtomicU64::new(0),
    script_errors: AtomicU64::new(0),
};

fn add(count: &AtomicU64) {
    count.fetch_add(1, Ordering::Relaxed);
}

impl Counts {
    /// A shard runs `query`.
    pub(super) fn query(&self, query: &Knn) {
        let count = match query.limit {
            Limit::Nearest(_) => &self.nearest,
            Limit::Distance(_) => &self.distance,
            Limit::Score(_) => &self.score,
        };
        add(&count.all);
        if query.filter.is_some() {
            add(&count.filtered);
        }
    }

    /// A shard ran the script `knn_score`, or could not.
    pub(crate) fn script(&self, failed: bool) {
        add(&self.scripts);
        if failed {
            add(&self.script_errors);
        }
    }

    /// The counts by their names.
    pub fn shown(&self) -> impl Iterator<Item = (&'static str, u64)> {
        [
            ("knn_query_requests", &self.nearest.all),
            ("knn_query_with_filter_requests", &self.nearest.filtered),
            ("max_distance_query_requests", &self.distance.all),
            (
                "max_distance_query_with_filter_requests",
                &self.distance.filtered,
            ),
            ("min_score_query_requests", &self.score.all),
            ("min_score_query_with_filter_requests", &self.score.filtered),
            ("script_query_requests", &self.scripts),
            ("script_query_errors", &self.script_errors),
        ]
        .into_iter()
        .map(|(name, count)| (name, count.load(Ordering::Relaxed)))
    }
}

#[cfg(test)]
mod tests;
