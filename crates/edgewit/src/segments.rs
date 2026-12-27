//! `GET /_segments` and `GET /{index}/_segments`: the segments of each shard copy.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/segment/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_cluster::state::Kind;
use edgewit_core::{
    catalog::IndexMeta,
    engine::Engine,
    kept_order,
    settings::Level,
    shard::maintenance::{Segment, segment_version},
};
use serde_json::{Map, Value, json};

use crate::{
    cluster::{
        Cluster,
        shards::segments::{Segments, gather},
    },
    cluster_state::copies::{self, Copy},
    index_options::{Closed, available_or_none},
    indices::blocking,
    node::Node,
    params, render,
};

type Params = Query<Vec<(String, String)>>;

/// The parameters besides the global ones. `verbose` adds nothing: tantivy keeps no memory for each segment.
const ALLOWED: &[&str] = &[
    "allow_no_indices",
    "expand_wildcards",
    "ignore_unavailable",
    "verbose",
];

/// Handles `GET /_segments`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or an invalid value.
#[utoipa::path(
    get,
    path = "/_segments",
    responses((status = 200, description = "The segments of each shard copy.", content_type = "application/json"))
)]
pub async fn all(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    answer(engine, &node, cluster, "_all", (&uri, &query)).await
}

/// Handles `GET /{index}/_segments`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or an invalid value, a 404 for a missing index.
#[utoipa::path(
    get,
    path = "/{index}/_segments",
    params(("index" = String, Path, description = "An index expression.")),
    responses((status = 200, description = "The segments of each shard copy.", content_type = "application/json"))
)]
pub async fn some(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    answer(engine, &node, cluster, &index, (&uri, &query)).await
}

async fn answer(
    engine: Arc<Engine>,
    node: &Node,
    cluster: Option<Arc<Cluster>>,
    expr: &str,
    (uri, query): (&Uri, &[(String, String)]),
) -> Result<Response, Response> {
    params::check(uri, query, ALLOWED)?;
    let pretty = render::is_pretty(query)?;
    params::boolean(query, "verbose")?;
    let expr = available_or_none(engine.catalog(), query, expr, Closed::LeftOut)?;
    let own = Arc::clone(&engine);
    let metas = blocking(move || {
        let catalog = own.catalog();
        let names = catalog.resolve_for(&expr, Level::MetadataRead)?;
        let metas = names.iter().filter_map(|name| catalog.get(name));
        Ok(metas.filter(|meta| !meta.closed).collect::<Vec<_>>())
    })
    .await?;
    let segments = gather(cluster.as_deref(), engine, node.id.clone()).await?;
    let state = cluster.map(|cluster| cluster.state());
    let (mut total, mut shown) = (0, 0);
    let mut indices = Map::new();
    for meta in &metas {
        let mut shards = Map::new();
        for copy in copies::of(meta, &node.id, state.as_deref()) {
            total += 1;
            let Some(rendered) = render_copy(meta, &copy, &segments) else {
                continue;
            };
            shown += 1;
            let copies = shards
                .entry(copy.shard.to_string())
                .or_insert_with(|| json!([]));
            if let Value::Array(copies) = copies {
                copies.push(rendered);
            }
        }
        indices.insert(meta.name.clone(), json!({ "shards": shards }));
    }
    let body = json!({
        "_shards": {"total": total, "successful": shown, "failed": 0},
        "indices": indices,
    });
    Ok(render::json(&body, pretty))
}

/// `copy` of a shard of `meta` with its segments; `None` when no node listed them.
fn render_copy(meta: &IndexMeta, copy: &Copy, segments: &Segments) -> Option<Value> {
    let node = copy.node.clone()?;
    let state = if copy.initializing {
        "INITIALIZING"
    } else {
        "STARTED"
    };
    let routing = json!({"state": state, "primary": copy.kind == Kind::Primary, "node": node});
    let segments = segments.get(&(meta.uuid.clone(), copy.shard, node))?;
    let sort = kept_order::shown(&meta.mappings);
    let shown: Map<String, Value> = segments
        .iter()
        .enumerate()
        .map(|(at, segment)| (format!("_{at}"), render_segment(at, segment, &sort)))
        .collect();
    Some(json!({
        "routing": routing,
        "num_committed_segments": segments.len(),
        "num_search_segments": segments.len(),
        "segments": shown,
    }))
}

/// The segment at place `at` of an index in the order `sort`. A refresh commits (spec §3 D5), so each one a search reads is committed.
fn render_segment(at: usize, segment: &Segment, sort: &[Value]) -> Value {
    let mut shown = json!({
        "generation": at,
        "num_docs": segment.docs,
        "deleted_docs": segment.deleted,
        "size_in_bytes": segment.bytes,
        "memory_in_bytes": 0,
        "committed": true,
        "search": true,
        "version": segment_version(),
        "compound": false,
    });
    if !sort.is_empty() {
        shown["sort"] = json!(sort);
    }
    shown
}
