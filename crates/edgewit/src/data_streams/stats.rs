//! `GET /_data_stream/_stats` and `GET /_data_stream/{name}/_stats`: each data stream's backing indices, size and
//! latest timestamp.
//! <https://docs.opensearch.org/3.10/im-plugin/data-streams/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{engine::Engine, error::IndexError, units};
use serde_json::{Value, json};

use super::Params;
use crate::{cluster::Cluster, health::Health, indices::blocking, params, render};

const PARAMS: &[&str] = &["human"];

/// Handles `GET /_data_stream/_stats`: every data stream.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_data_stream/_stats",
    responses((status = 200, description = "The data streams' sizes and latest timestamps.", content_type = "application/json"))
)]
pub async fn all(
    engine: State<Arc<Engine>>,
    cluster: State<Option<Arc<Cluster>>>,
    uri: Uri,
    query: Params,
) -> Result<Response, Response> {
    answer(engine, cluster, None, uri, query).await
}

/// Handles `GET /_data_stream/{name}/_stats`: `name` is a comma list of names and `*` globs.
///
/// # Errors
///
/// 400 for an unrecognized parameter, 404 for a missing name.
#[utoipa::path(
    get,
    path = "/_data_stream/{name}/_stats",
    params(("name" = String, Path, description = "Data stream names or `*` globs.")),
    responses((status = 200, description = "The data streams' sizes and latest timestamps.", content_type = "application/json"))
)]
pub async fn some(
    engine: State<Arc<Engine>>,
    cluster: State<Option<Arc<Cluster>>>,
    Path(name): Path<String>,
    uri: Uri,
    query: Params,
) -> Result<Response, Response> {
    answer(engine, cluster, Some(name), uri, query).await
}

async fn answer(
    State(engine): State<Arc<Engine>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    names: Option<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let human = params::boolean(&query, "human")?.unwrap_or(false);
    let shown =
        blocking(move || stats(&engine, cluster.as_deref(), names.as_deref(), human)).await?;
    Ok(render::json(&shown, pretty))
}

fn stats(
    engine: &Engine,
    cluster: Option<&Cluster>,
    names: Option<&str>,
    human: bool,
) -> Result<Value, IndexError> {
    let streams = engine.catalog().streams(names)?;
    let (mut total, mut successful, mut backing, mut size) = (0, 0, 0, 0);
    let mut shown = Vec::with_capacity(streams.len());
    for stream in &streams {
        let mut bytes = 0;
        for meta in &stream.indices {
            bytes += engine.stats_of(&meta.name)?.2;
            total += u64::from(meta.settings.number_of_shards)
                * (1 + u64::from(meta.settings.number_of_replicas));
        }
        successful += Health::of_some(engine, cluster, &stream.indices).active;
        backing += stream.indices.len();
        size += bytes;
        let mut entry = json!({
            "data_stream": stream.name,
            "backing_indices": stream.indices.len(),
            "store_size_bytes": bytes,
            "maximum_timestamp": engine.latest_timestamp(stream)?,
        });
        if human {
            entry["store_size"] = units::bytes_text(bytes).into();
        }
        shown.push(entry);
    }
    let mut out = json!({
        "_shards": {"total": total, "successful": successful, "failed": 0},
        "data_stream_count": streams.len(),
        "backing_indices": backing,
        "total_store_size_bytes": size,
        "data_streams": shown,
    });
    if human {
        out["total_store_size"] = units::bytes_text(size).into();
    }
    Ok(out)
}
