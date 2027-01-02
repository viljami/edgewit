//! The sections of `_nodes/stats` about parts that Edgewit has in another shape, or not at all (ADR 0520). Those that it
//! has not say what is true of it: nothing was refused, and nothing is kept.

use edgewit_core::{
    engine::Engine,
    error::IndexError,
    index_stats::{self, Asked},
    search::repeated::shelf,
};
use serde_json::{Value, json};

use super::{between, system};
use crate::node::Node;

/// Adds those of `metrics` to `out`.
pub(super) fn add(
    out: &mut Value,
    metrics: &[&str],
    node: &Node,
    engine: &Engine,
) -> Result<(), IndexError> {
    for metric in metrics {
        let section = match *metric {
            "transport" => between::transport(node),
            "discovery" => between::discovery(node),
            "task_cancellation" => match node.tasks.get() {
                Some(tasks) => tasks.stopped(),
                None => continue,
            },
            "shard_indexing_pressure" => json!({
                "stats": {},
                "total_rejections_breakup_shadow_mode": {
                    "node_limits": 0,
                    "no_successful_request_limits": 0,
                    "throughput_degradation_limits": 0,
                },
                "enabled": false,
                "enforced": false,
            }),
            "segment_replication_backpressure" => json!({"total_rejected_requests": 0}),
            "repositories" => json!([]),
            "caches" => caches(engine)?,
            // No pinned timestamps are fetched.
            "remote_store" => json!({"last_successful_fetch_of_pinned_timestamps": -1}),
            _ => continue,
        };
        out[*metric] = section;
    }
    // OpenSearch shows it whatever was asked for. Edgewit has no other memory than that.
    if let Some(bytes) = system::own_memory() {
        out["native_memory"] = json!({"total_estimated_bytes": bytes});
    }
    Ok(())
}

/// The request cache, the only one that OpenSearch lists here.
fn caches(engine: &Engine) -> Result<Value, IndexError> {
    let asked = Asked {
        metrics: &["request_cache"],
        ..Asked::default()
    };
    let totals = index_stats::node_totals(engine, &asked)?;
    let counts = &totals["request_cache"];
    Ok(json!({
        "request_cache": {
            "size_in_bytes": counts["memory_size_in_bytes"],
            "evictions": counts["evictions"],
            "hit_count": counts["hit_count"],
            "miss_count": counts["miss_count"],
            "item_count": shelf::kept(),
            "store_name": "opensearch_onheap",
        },
    }))
}
