//! The counters of indices in `_cat/indices`: those of all their shards, and those of their primaries alone.

use std::{collections::HashMap, sync::Arc};

use axum::response::Response;
use edgewit_core::{date_render, engine::Engine, index_stats::add};
use serde_json::{Value, json};

use super::{columns::INDICES, table::Cell};
use crate::cluster::{Cluster, shards};

/// The statistics of an index, as `_stats` has them.
#[derive(Debug)]
pub(super) struct Sums {
    total: Value,
    primaries: Value,
}

/// The statistics of every index, by its uuid.
pub(super) async fn sums(
    cluster: Option<&Cluster>,
    engine: Arc<Engine>,
) -> Result<HashMap<String, Sums>, Response> {
    let copies = shards::counters(cluster, engine, "").await?;
    let state = cluster.map(Cluster::state);
    let mut sums: HashMap<String, Sums> = HashMap::new();
    for copy in copies {
        let is_primary = state.as_ref().is_none_or(|state| {
            let copies = state.copies(&copy.uuid, copy.shard);
            copies.is_some_and(|copies| copies.primary.as_ref() == Some(&copy.node))
        });
        let index = sums.entry(copy.uuid).or_insert_with(|| Sums {
            total: json!({}),
            primaries: json!({}),
        });
        add(&mut index.total, &copy.stats);
        if is_primary {
            add(&mut index.primaries, &copy.stats);
        }
    }
    Ok(sums)
}

impl Sums {
    /// What they have for `column`.
    pub(super) fn cell(&self, column: &str) -> Option<Cell> {
        let of = if column.starts_with("pri.") {
            &self.primaries
        } else {
            &self.total
        };
        let newest = || of["indexing"]["max_last_index_request_timestamp"].as_u64();
        Some(match column {
            "memory.total" | "pri.memory.total" => {
                Cell::Bytes(of["fielddata"]["memory_size_in_bytes"].as_u64()?)
            }
            "last_index_request_timestamp" => Cell::Number(newest()?),
            "last_index_request_timestamp_string" => {
                let newest = newest().filter(|newest| *newest > 0)?;
                date_render::render("strict_date_time", i64::try_from(newest).ok()?).into()
            }
            _ => return INDICES.counted(column, of),
        })
    }
}
