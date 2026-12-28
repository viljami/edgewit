//! `_upgrade` (ADR 0404): how much of the indices was written by an older version, and the request that rewrites it. Every
//! version of Edgewit reads the segments of the ones before it as they are, so there is never anything to rewrite: an
//! upgrade makes the indices durable, as OpenSearch's does at its end, and says which version they are at.

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{engine::Engine, settings::Level, units};
use serde_json::{Map, Value, json};

use crate::{
    cluster::Cluster,
    copies::{self, Style},
    index_options::{self, Closed, available_or_none},
    indices::{blocking, reject_path},
    node::Node,
    params, render,
    segments::Listed,
};

type Params = Query<Vec<(String, String)>>;

/// Handles `GET /_upgrade`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or an invalid value.
#[utoipa::path(
    get,
    path = "/_upgrade",
    responses((status = 200, description = "The size of the indices, and how much of it an older version wrote: nothing.", content_type = "application/json"))
)]
pub async fn status_of_all(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    status(engine, &node, cluster, "_all", (&uri, &query)).await
}

/// Handles `GET /{index}/_upgrade`.
///
/// # Errors
///
/// As `/_upgrade`, and a 404 for a missing index.
#[utoipa::path(
    get,
    path = "/{index}/_upgrade",
    params(("index" = String, Path, description = "An index expression.")),
    responses((status = 200, description = "The size of the indices, and how much of it an older version wrote: nothing.", content_type = "application/json"))
)]
pub async fn status_of_some(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    status(engine, &node, cluster, &index, (&uri, &query)).await
}

/// Handles `POST /_upgrade`.
///
/// # Errors
///
/// A 400 for a bad parameter, a 503 during recovery.
#[utoipa::path(
    post,
    path = "/_upgrade",
    responses((status = 200, description = "The version that each index is at; `_shards` counts the copies.", content_type = "application/json"))
)]
pub async fn upgrade_all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    upgrade(engine, None, &uri, &query).await
}

/// Handles `POST /{index}/_upgrade`.
///
/// # Errors
///
/// As `/_upgrade`, a 403 for an index with a block on its metadata and a 404 for a missing index.
#[utoipa::path(
    post,
    path = "/{index}/_upgrade",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "The version that each index is at; `_shards` counts the copies.", content_type = "application/json"))
)]
pub async fn upgrade_some(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    upgrade(engine, Some(index), &uri, &query).await
}

async fn status(
    engine: Arc<Engine>,
    node: &Node,
    cluster: Option<Arc<Cluster>>,
    expr: &str,
    (uri, query): (&Uri, &[(String, String)]),
) -> Result<Response, Response> {
    params::check(uri, query, &[&["human"], index_options::OPTIONS].concat())?;
    let pretty = render::is_pretty(query)?;
    let human = params::boolean(query, "human")?.unwrap_or(false);
    let expr = available_or_none(engine.catalog(), query, expr, Closed::LeftOut)?;
    let listed = Listed::of(engine, node, cluster, expr).await?;
    let mut total = 0;
    let mut indices = Map::new();
    for meta in &listed.metas {
        let segments = listed.copies(meta).filter_map(|(_, segments)| segments);
        let bytes = segments.flatten().map(|segment| segment.bytes).sum();
        total += bytes;
        indices.insert(meta.name.clone(), sizes(bytes, human));
    }
    let mut body = sizes(total, human);
    body["indices"] = indices.into();
    Ok(render::json(&body, pretty))
}

/// `bytes` of which none needs an upgrade.
fn sizes(bytes: u64, human: bool) -> Value {
    let sizes = [
        ("size", bytes),
        ("size_to_upgrade", 0),
        ("size_to_upgrade_ancient", 0),
    ];
    let mut shown = Map::new();
    for (name, bytes) in sizes {
        if human {
            shown.insert(name.to_owned(), units::bytes_text(bytes).into());
        }
        shown.insert(format!("{name}_in_bytes"), json!(bytes));
    }
    shown.into()
}

async fn upgrade(
    engine: Arc<Engine>,
    index: Option<String>,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    if let Some(index) = &index {
        reject_path(&Method::POST, uri.path(), index)?;
    }
    let allowed = [&["human", "only_ancient_segments"], index_options::OPTIONS].concat();
    params::check(uri, query, &allowed)?;
    for flag in ["human", "only_ancient_segments"] {
        params::boolean(query, flag)?;
    }
    let pretty = render::is_pretty(query)?;
    let expr = index.as_deref().unwrap_or("_all");
    let expr = available_or_none(engine.catalog(), query, expr, Closed::LeftOut)?;
    let done = blocking(move || {
        engine.catalog().resolve_for(&expr, Level::MetadataWrite)?;
        engine.refresh(&expr)
    })
    .await?;
    Ok(copies::answer(done, Style::Upgraded, pretty))
}

#[cfg(test)]
mod tests;
