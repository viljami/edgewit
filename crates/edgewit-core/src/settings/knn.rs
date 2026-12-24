//! The settings of an index's vectors (ADR 0187). `index.knn` decides whether the `knn` query searches them; the others tune
//! the structures that OpenSearch builds, and change nothing in Edgewit.
//! <https://docs.opensearch.org/3.10/vector-search/settings/#index-settings>

use super::{IndexSettings, at_least, boolean, whole};
use crate::{error::IndexError, mapping::SearchedBy};

const KNN: &str = "index.knn";
const EF_SEARCH: &str = "index.knn.algo_param.ef_search";
/// How many vectors a segment needs for OpenSearch to build a structure at all: -1 for never.
const APPROXIMATE_THRESHOLD: &str = "index.knn.advanced.approximate_threshold";
const EXACT_SEARCH_THRESHOLD: &str = "index.knn.advanced.filtered_exact_search_threshold";
const MEMORY_OPTIMIZED: &str = "index.knn.memory_optimized_search";
const DERIVED_SOURCE: &str = "index.knn.derived_source.enabled";
const FLAGS: [&str; 5] = [
    KNN,
    MEMORY_OPTIMIZED,
    DERIVED_SOURCE,
    "index.knn.disk.vector.shard_level_rescoring_disabled",
    "index.knn.faiss.efficient_filter.disable_exact_search",
];

impl IndexSettings {
    /// What searches its vectors, by `index.knn`.
    #[must_use]
    pub fn knn(&self) -> SearchedBy {
        match self.without_effect.get(KNN).map(String::as_str) {
            Some("true") => SearchedBy::Nearness,
            _ => SearchedBy::Scripts,
        }
    }
}

/// Whether `key` is one of these settings.
pub(super) fn is_known(key: &str) -> bool {
    FLAGS.contains(&key)
        || [EF_SEARCH, APPROXIMATE_THRESHOLD, EXACT_SEARCH_THRESHOLD].contains(&key)
}

/// Whether `key` is one of these settings and fixed at creation.
pub(super) fn is_fixed(key: &str) -> bool {
    [KNN, MEMORY_OPTIMIZED, DERIVED_SOURCE].contains(&key)
}

/// Checks `value` as OpenSearch does.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub(super) fn check(key: &str, value: &str) -> Result<(), IndexError> {
    match key {
        EF_SEARCH => at_least(key, value, 2).map(drop),
        APPROXIMATE_THRESHOLD | EXACT_SEARCH_THRESHOLD => {
            whole::<i32, i32>(key, value, -1).map(drop)
        }
        _ => boolean(value).map(drop),
    }
}

#[cfg(test)]
mod tests;
