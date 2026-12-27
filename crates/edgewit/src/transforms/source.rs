//! What a transform reads: the indices behind its `source_index`, and how far they are.

use axum::{
    Router,
    http::{Extensions, Method},
};
use edgewit_core::{catalog::IndexMeta, engine::Engine};
use edgewit_transform::{
    definition::Definition,
    state::{Checkpoint, Checkpoints},
    target,
};
use serde_json::json;

use crate::{
    internal::{Failed, send_with},
    sm_jobs::encode,
};

/// Why a source without an index is refused.
pub(super) const NO_INDEX: &str = "No specified source index exist in the cluster";

/// The indices behind the expression `source`, in the order of their names.
pub(super) fn indices(engine: &Engine, source: &str) -> Vec<IndexMeta> {
    let catalog = engine.catalog();
    let mut names = catalog.resolve(source).unwrap_or_default();
    names.sort();
    names.iter().filter_map(|name| catalog.get(name)).collect()
}

/// Why `transform` cannot group the documents of `indices`.
pub(super) fn issues(transform: &Definition, indices: &[IndexMeta]) -> Vec<String> {
    let of_index = |meta: &IndexMeta| {
        target::issues(transform, &meta.name, &meta.mappings).collect::<Vec<String>>()
    };
    indices.iter().flat_map(of_index).collect()
}

/// The path that searches `index`, on its primaries: a replica may not have what was written last. With `shard`, only
/// that one.
pub(super) fn search_path(index: &str, shard: Option<usize>) -> String {
    let index: Vec<String> = index.split(',').map(encode).collect();
    let shard = shard.map_or_else(String::new, |shard| format!("_shards:{shard}%7C"));
    format!(
        "/{}/_search?allow_partial_search_results=false&preference={shard}_primary",
        index.join(",")
    )
}

/// The newest `_seq_no` that a search finds in each shard of `indices`. OpenSearch asks for the last one that was
/// written, and so passes over documents that a search does not find yet.
pub(super) async fn newest(api: &Router, indices: &[IndexMeta]) -> Result<Checkpoints, Failed> {
    let body = json!({
        "size": 0, "track_total_hits": false,
        "aggregations": {"newest": {"max": {"field": "_seq_no"}}}
    });
    let mut newest = Checkpoints::new();
    for meta in indices {
        let mut shards = Vec::new();
        for number in 0..meta.settings.number_of_shards {
            let shard = usize::try_from(number).unwrap_or_default();
            let path = search_path(&meta.name, Some(shard));
            let extensions = Extensions::new();
            let answer =
                send_with(api.clone(), Method::POST, &path, Some(&body), extensions).await?;
            let found = answer["aggregations"]["newest"]["value"].as_f64();
            shards.push(found.and_then(|found| format!("{found:.0}").parse().ok()));
        }
        let uuid = meta.uuid.clone();
        newest.insert(meta.name.clone(), Checkpoint { uuid, shards });
    }
    Ok(newest)
}
