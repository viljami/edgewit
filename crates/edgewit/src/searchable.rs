//! Indices searched from a snapshot on this node (ADR 0143): the size of its cache, and what `_nodes/stats` says of it.

use std::path::Path;

use edgewit_core::searchable::cache::CacheStats;
use serde_json::{Value, json};

use crate::{cluster::disk, config::cluster::Node, memory, nodes_stats::system};

/// The setting of the cache's size.
pub const SETTING: &str = "node.search.cache.size";

/// What a node with no role but `warm` gives its cache, as in OpenSearch.
const DEDICATED: &str = "80%";

fn is_warm(node: &Node) -> bool {
    node.roles.iter().any(|role| role == "warm")
}

/// Why the setting cannot run: the key and the reason, or `None`.
pub(crate) fn check(node: &Node) -> Option<(&'static str, String)> {
    match &node.search.cache.size {
        Some(size) if memory::share(size, 0).is_none() => Some((
            SETTING,
            "must be a percentage of the disk, such as 50%, or a size, such as 100gb".to_owned(),
        )),
        None if is_warm(node) && node.roles.len() > 1 => Some((
            SETTING,
            "is needed on a node with the [warm] role and others: how much of the disk it may use for the snapshots \
             it searches"
                .to_owned(),
        )),
        _ => None,
    }
}

/// The bytes the cache of `node` may hold on the disk of `data_dir`.
#[must_use]
pub fn cache_size(node: &Node, data_dir: &Path) -> u64 {
    let size = node.search.cache.size.as_deref().unwrap_or(DEDICATED);
    let disk = disk::usage(data_dir).map_or(0, |disk| disk.total);
    memory::share(size, disk).unwrap_or(0)
}

/// The cache as `aggregate_file_cache` of `_nodes/stats`. All of it is parts of files, OpenSearch's blocks.
pub(crate) fn file_cache(stats: CacheStats) -> Value {
    let part = |stats: CacheStats| {
        json!({
            "active_in_bytes": 0,
            "used_in_bytes": stats.used,
            "pinned_in_bytes": 0,
            "evictions_in_bytes": stats.evicted,
            "removed_in_bytes": 0,
            "active_percent": 0,
            "hit_count": stats.hits,
            "miss_count": stats.misses,
        })
    };
    let mut cache = part(stats);
    cache["timestamp"] = json!(system::now_millis());
    cache["total_in_bytes"] = json!(stats.size);
    let percent = u128::from(stats.used) * 100 / u128::from(stats.size.max(1));
    cache["used_percent"] = json!(u64::try_from(percent).unwrap_or(u64::MAX));
    for (name, stats) in [
        ("over_all_stats", stats),
        ("full_file_stats", CacheStats::default()),
        ("block_file_stats", stats),
        ("pinned_file_stats", CacheStats::default()),
    ] {
        cache[name] = part(stats);
    }
    cache
}

#[cfg(test)]
mod tests;
