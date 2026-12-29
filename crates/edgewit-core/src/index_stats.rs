//! `GET [/{index}]/_stats[/{metric}]` (T-154, ADR 0465): per-index statistics in OpenSearch's shape. The counters of
//! operations count since the index was opened, as OpenSearch's count since its node started.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/stats/>

use crate::settings::Level;
use serde_json::{Map, Value, json};

use crate::{engine::Engine, error::IndexError, search::Target};
use section::Figures;
pub use sum::add;

/// The metrics of indices, as OpenSearch 3.10.1 knows them.
pub const SUPPORTED: &[&str] = &[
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
    "translog",
    "warmer",
];

/// The metrics `list` (a comma list, or every one when `None` or `_all`) asks for, in their order.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` naming the request `path` and the unknown metrics.
pub fn metrics(path: &str, list: Option<&str>) -> Result<Vec<&'static str>, IndexError> {
    let Some(list) = list.filter(|list| *list != "_all") else {
        return Ok(SUPPORTED.to_vec());
    };
    let asked: Vec<&str> = list.split(',').collect();
    if asked.contains(&"_all") {
        return Err(IndexError::illegal_argument(format!(
            "request [{path}] contains _all and individual metrics [{list}]"
        )));
    }
    let unknown: Vec<&str> = asked
        .iter()
        .copied()
        .filter(|metric| !SUPPORTED.contains(metric))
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

/// What a request for statistics asks for.
#[derive(Debug, Clone, Copy, Default)]
pub struct Asked<'a> {
    /// Some of [`SUPPORTED`].
    pub metrics: &'a [&'a str],
    /// The groups of searches: a comma list of names and patterns, or `_all`.
    pub groups: &'a str,
    /// The fields whose part of `completion` and of `fielddata` is shown too: comma lists of names and patterns.
    pub completion_fields: Option<&'a str>,
    pub fielddata_fields: Option<&'a str>,
    /// Whether `segments` shows the bytes of each kind of file.
    pub file_sizes: bool,
    /// The id of the node, when each shard is to be shown.
    pub shards_of: Option<&'a str>,
}

/// One shard's statistics; an index's are the sum of its shards'.
fn of_shard((meta, shard): &Target, asked: &Asked<'_>) -> Map<String, Value> {
    Figures::of(meta, shard, asked).section(asked)
}

/// Puts what only a single shard has into its `section`: the numbers of its operations, and where it is.
fn alone(engine: &Engine, (_, shard): &Target, section: &mut Value) {
    let next = shard.counters.snapshot().wal.next_seq_no;
    let newest = i64::try_from(next).unwrap_or(i64::MAX) - 1;
    let path = engine.data_dir().to_string_lossy();
    section["seq_no"] = json!({
        "max_seq_no": newest,
        "local_checkpoint": newest,
        "global_checkpoint": newest,
    });
    section["shard_path"] = json!({
        "state_path": path,
        "data_path": path,
        "is_custom_data_path": false,
    });
}

/// What `_cat/indices` and `_cat/shards` show of a shard: every metric.
#[must_use]
pub fn of_copy(engine: &Engine, target: &Target) -> Value {
    let asked = Asked {
        metrics: SUPPORTED,
        ..Asked::default()
    };
    let mut section = Value::Object(of_shard(target, &asked));
    alone(engine, target, &mut section);
    section
}

/// The `_stats` answer for the indices `expr` names: `primaries` sums the primaries on this node, `total` every copy.
///
/// # Errors
///
/// 404 `index_not_found_exception` for a missing concrete index; `i_o_exception`.
pub fn stats(engine: &Engine, expr: &str, asked: &Asked<'_>) -> Result<Value, IndexError> {
    engine.catalog().resolve_for(expr, Level::MetadataRead)?;
    let targets = engine.held(expr)?;
    let mut all = json!({"primaries": {}, "total": {}});
    let mut indices = Map::new();
    let mut shards = 0;
    for target in &targets {
        let meta = &target.0;
        let section = Value::Object(of_shard(target, asked));
        let number = target.1.number();
        let primary = engine.is_local(&meta.uuid, number);
        if primary {
            shards += meta.settings.copies();
        }
        let entry = indices
            .entry(meta.name.clone())
            .or_insert_with(|| json!({"uuid": meta.uuid, "primaries": {}, "total": {}}));
        for sums in [&mut all, &mut *entry] {
            if primary {
                add(&mut sums["primaries"], &section);
            }
            add(&mut sums["total"], &section);
        }
        if let Some(node) = asked.shards_of {
            let mut listed = section;
            alone(engine, target, &mut listed);
            listed["routing"] = json!({
                "state": "STARTED",
                "primary": primary,
                "node": node,
                "relocating_node": null,
            });
            entry["shards"][number.to_string()] = json!([listed]);
        }
    }
    Ok(json!({
        "_shards": {"total": shards, "successful": targets.len(), "failed": 0},
        "_all": all,
        "indices": indices,
    }))
}

/// The `indices` section of `_nodes/stats`: what is `asked`, summed over every copy on this node, and zero when there
/// is none.
///
/// # Errors
///
/// `i_o_exception` when an index cannot be read.
pub fn node_totals(engine: &Engine, asked: &Asked<'_>) -> Result<Value, IndexError> {
    let every = crate::catalog::with_hidden("_all");
    let targets = engine.held(&every)?;
    let mut all = Value::Object(Figures::default().section(asked));
    for target in &targets {
        add(&mut all, &Value::Object(of_shard(target, asked)));
    }
    Ok(all)
}

mod section;
mod sum;

#[cfg(test)]
mod tests;
