//! `PUT /_snapshot/{repository}/{snapshot}/_clone/{target}` (ADR 0065): a new snapshot of some of a snapshot's
//! indices, in the same repository. It lists the same document chunks (ADR 0064), so nothing is copied but the
//! lists. Every node sees the repository's directory, so in a cluster the node asked does it.
//! <https://docs.opensearch.org/3.10/api-reference/snapshots/clone-snapshot/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{
    catalog::glob_matches,
    engine::Engine,
    error::{ErrorKind, IndexError},
    snapshot::layout,
};
use serde_json::{Value, json};

use crate::{
    error::OpenSearchError, indices::blocking, node::Node, params, render, snapshot_limit,
    snapshot_patterns::Patterns,
};

/// Handles `PUT /_snapshot/{repository}/{snapshot}/_clone/{target}`.
///
/// # Errors
///
/// 400 for a bad parameter, a body without `indices`, or a target name that is taken or invalid; 404 for a missing
/// repository or snapshot.
#[utoipa::path(
    put,
    path = "/_snapshot/{repository}/{snapshot}/_clone/{target}",
    params(
        ("repository" = String, Path, description = "The repository."),
        ("snapshot" = String, Path, description = "The snapshot to clone."),
        ("target" = String, Path, description = "The new snapshot's name."),
    ),
    responses((status = 200, description = "Acknowledged.", content_type = "application/json"))
)]
pub async fn clone(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    Path((repository, source, target)): Path<(String, String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["cluster_manager_timeout", "master_timeout"])?;
    let pretty = render::is_pretty(&query)?;
    let body: Value = serde_json::from_slice(&body)
        .map_err(|_| OpenSearchError::from(IndexError::parse("request body is required")))?;
    let patterns = match &body["indices"] {
        Value::String(list) => list.split(',').map(str::to_owned).collect::<Vec<_>>(),
        Value::Array(list) => list
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    };
    if patterns.is_empty() {
        return Err(OpenSearchError::from(IndexError::illegal_argument(
            "Validation Failed: 1: indices patterns are empty;",
        ))
        .into());
    }
    blocking(move || {
        let location = engine.repositories().for_snapshots(&repository)?;
        crate::snapshots::validate_name(&repository, &target)?;
        let info = engine.repositories().snapshot(&location, &repository, &source)?;
        // A running snapshot is not in the repository yet, so OpenSearch does not find it.
        if info.in_progress {
            return Err(layout::missing(&repository, &source));
        }
        if layout::exists(&location, &target) {
            return Err(IndexError::of(
                ErrorKind::InvalidSnapshotNameException,
                format!("[{repository}:{target}] Invalid snapshot name [{target}], snapshot with the same name already exists"),
            ));
        }
        snapshot_limit::check(&engine, &node, &repository, &target)?;
        let mut clone = info.clone();
        clone.snapshot.clone_from(&target);
        clone.taker = None;
        clone.uuid = edgewit_core::id::generate()?;
        let Patterns { chosen, excluded } = Patterns::of(&patterns);
        let names = |list: &[&str], name: &str| list.iter().any(|pattern| glob_matches(pattern, name));
        clone
            .indices
            .retain(|name, _| names(&chosen, name) && !names(&excluded, name));
        clone.start_time_in_millis = crate::snapshots::now();
        (clone.shards_total, clone.shards_failed) = (0, 0);
        for (name, index) in &clone.indices {
            for number in 0..index.shards {
                clone.shards_total += 1;
                if layout::has_shard(&location, &source, name, number) {
                    layout::copy_shard(&location, &source, &target, name, number)?;
                } else {
                    clone.shards_failed += 1;
                }
            }
        }
        clone.end_time_in_millis = crate::snapshots::now();
        layout::write_info(&location, &clone)?;
        Ok(())
    })
    .await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}
