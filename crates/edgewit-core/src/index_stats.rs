//! `GET [/{index}]/_stats[/{metric}]` (T-154): per-index statistics in OpenSearch's shape. Edgewit reports `docs`,
//! `store`, `indexing`, `search` and `refresh`; the operation counters count since the index was opened, as
//! OpenSearch's count since its node started.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/stats/>

use crate::settings::Level;
use serde_json::{Map, Value, json};

use std::collections::BTreeMap;

use crate::{
    engine::Engine,
    error::IndexError,
    search::Target,
    shard::counters::{Snapshot, groups::Group},
};

/// The metrics Edgewit reports, in OpenSearch's order.
pub const SUPPORTED: &[&str] = &["docs", "store", "indexing", "search", "refresh"];

/// Every metric OpenSearch 3.10.1 knows; the others are accepted and left out of the answer.
const KNOWN: &[&str] = &[
    "_all",
    "completion",
    "docs",
    "fielddata",
    "flush",
    "get",
    "indexing",
    "merge",
    "query_cache",
    "recovery",
    "refresh",
    "request_cache",
    "search",
    "segments",
    "store",
    "suggest",
    "translog",
    "warmer",
];

/// The metrics `list` (a comma list, or every one when `None` or `_all`) asks for, of those Edgewit reports.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` naming the request `path` and the unknown metrics.
pub fn metrics(path: &str, list: Option<&str>) -> Result<Vec<&'static str>, IndexError> {
    let Some(list) = list.filter(|list| *list != "_all") else {
        return Ok(SUPPORTED.to_vec());
    };
    let asked: Vec<&str> = list.split(',').collect();
    let unknown: Vec<&str> = asked
        .iter()
        .copied()
        .filter(|metric| !KNOWN.contains(metric))
        .collect();
    match unknown.as_slice() {
        [] => {}
        [one] => {
            return Err(IndexError::illegal_argument(format!(
                "request [{path}] contains unrecognized metric: [{one}]"
            )));
        }
        many => {
            return Err(IndexError::illegal_argument(format!(
                "request [{path}] contains unrecognized metrics: [{}]",
                many.join(", ")
            )));
        }
    }
    Ok(SUPPORTED
        .iter()
        .copied()
        .filter(|metric| asked.contains(metric))
        .collect())
}

/// One shard's statistics, the metrics `metrics` names; an index's are the sum of its shards'.
fn of_shard((_, shard): &Target, metrics: &[&str], groups: &str) -> Map<String, Value> {
    let searcher = shard.searcher();
    let deleted: u64 = searcher
        .segment_readers()
        .iter()
        .map(|reader| u64::from(reader.num_deleted_docs()))
        .sum();
    let figures = Figures {
        docs: searcher.num_docs(),
        deleted,
        bytes: shard.size_on_disk(),
        counters: shard.counters.snapshot(),
        groups: shard.counters.groups.named(groups),
    };
    section(&figures, metrics)
}

/// What one shard's section is made of; zero for a node without indices.
#[derive(Default)]
struct Figures {
    docs: u64,
    deleted: u64,
    bytes: u64,
    counters: Snapshot,
    groups: BTreeMap<String, Group>,
}

/// The metrics `metrics` names, in OpenSearch's shape.
fn section(figures: &Figures, metrics: &[&str]) -> Map<String, Value> {
    let Figures {
        docs,
        deleted,
        bytes,
        counters,
        groups,
    } = figures;
    let mut out = Map::new();
    for metric in metrics {
        let value = match *metric {
            "docs" => json!({"count": docs, "deleted": deleted}),
            "store" => json!({"size_in_bytes": bytes, "reserved_in_bytes": 0}),
            "indexing" => json!({
                "index_total": counters.index_total,
                "index_time_in_millis": counters.index_time_ms,
                "index_current": 0,
                "index_failed": counters.index_failed,
                "delete_total": counters.delete_total,
                "delete_time_in_millis": 0,
                "delete_current": 0,
                "noop_update_total": counters.noop_update_total,
                "is_throttled": false,
                "throttle_time_in_millis": 0,
            }),
            "search" => {
                let mut all = searches(counters.query_total, counters.query_time_ms);
                all["open_contexts"] = json!(0);
                for (name, group) in groups {
                    all["groups"][name] = searches(group.query_total, group.query_time_ms);
                }
                all
            }
            _ => json!({
                "total": counters.refresh_total,
                "total_time_in_millis": 0,
                "external_total": counters.refresh_total,
                "external_total_time_in_millis": 0,
                "listeners": 0,
            }),
        };
        out.insert((*metric).to_owned(), value);
    }
    out
}

/// How many searches ran, and for how long.
fn searches(total: u64, millis: u64) -> Value {
    json!({
        "query_total": total,
        "query_time_in_millis": millis,
        "query_current": 0,
        "fetch_total": total,
        "fetch_time_in_millis": 0,
        "fetch_current": 0,
        "scroll_total": 0,
        "scroll_time_in_millis": 0,
        "scroll_current": 0,
        "suggest_total": 0,
        "suggest_time_in_millis": 0,
        "suggest_current": 0,
    })
}

/// Adds `more` into `sum`: numbers add up, `false` flags stay.
fn add(sum: &mut Value, more: &Value) {
    match (sum, more) {
        (Value::Object(sum), Value::Object(more)) => {
            for (key, value) in more {
                match sum.get_mut(key) {
                    Some(existing) => add(existing, value),
                    None => {
                        sum.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (sum @ Value::Number(_), Value::Number(more)) => {
            *sum = json!(sum.as_u64().unwrap_or(0) + more.as_u64().unwrap_or(0));
        }
        _ => {}
    }
}

/// The `_stats` answer for the indices `expr` names: `primaries` sums the primaries on this node, `total` every copy. `groups` names
/// those of the searches: a comma list of names and patterns, or `_all`.
///
/// # Errors
///
/// 404 `index_not_found_exception` for a missing concrete index; `i_o_exception`.
pub fn stats(
    engine: &Engine,
    expr: &str,
    metrics: &[&str],
    groups: &str,
) -> Result<Value, IndexError> {
    engine.catalog().resolve_for(expr, Level::MetadataRead)?;
    let targets = engine.held(expr)?;
    let mut all = json!({"primaries": {}, "total": {}});
    let mut indices = Map::new();
    let mut shards = 0;
    for target in &targets {
        let meta = &target.0;
        let section = Value::Object(of_shard(target, metrics, groups));
        let primary = engine.is_local(&meta.uuid, target.1.number());
        if primary {
            shards += meta.settings.copies();
        }
        let entry = indices
            .entry(meta.name.clone())
            .or_insert_with(|| json!({"uuid": meta.uuid, "primaries": {}, "total": {}}));
        for sums in [&mut all, entry] {
            if primary {
                add(&mut sums["primaries"], &section);
            }
            add(&mut sums["total"], &section);
        }
    }
    Ok(json!({
        "_shards": {"total": shards, "successful": targets.len(), "failed": 0},
        "_all": all,
        "indices": indices,
    }))
}

/// The `indices` section of `_nodes/stats`: the metrics `metrics` names, summed over every copy on this node, and
/// zero when there is none, with the `groups` of the searches as [`stats`] reads them.
///
/// # Errors
///
/// `i_o_exception` when an index cannot be read.
pub fn node_totals(engine: &Engine, metrics: &[&str], groups: &str) -> Result<Value, IndexError> {
    let every = crate::catalog::with_hidden("_all");
    let targets = engine.held(&every)?;
    let mut all = Value::Object(section(&Figures::default(), metrics));
    for target in &targets {
        add(&mut all, &Value::Object(of_shard(target, metrics, groups)));
    }
    Ok(all)
}

#[cfg(test)]
mod tests;
