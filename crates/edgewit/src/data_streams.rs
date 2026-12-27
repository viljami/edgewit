//! Data streams (ADR 0130): `PUT`, `GET` and `DELETE /_data_stream/{name}`, `GET /_data_stream` and their `_stats`.
//! <https://docs.opensearch.org/3.10/im-plugin/data-streams/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, Uri},
    response::Response,
};
use edgewit_core::{
    catalog::IndexMeta,
    data_stream::{Backing, Stream, modify},
    engine::Engine,
    error::IndexError,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    cluster::Cluster, documented, health::Health, indices::blocking, params, render,
    state::AppState,
};

pub mod stats;

/// Marks a request of a restore or a resize: a data stream is made of the backing indices it put back ([`Adopted`]),
/// and an index is created as its body says, without a template's part. Only a node sends it: a coordinating node removes it from a client's request, and a single node does not read it.
pub const ADOPT: &str = "x-edgewit-adopt";

/// The first release whose nodes know data streams: an older one would drop them from the cluster state.
const SINCE: (u64, u64) = (6, 1);

type Params = Query<Vec<(String, String)>>;

/// The indices a restore put back, and what they are backing indices of.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Adopted {
    pub(crate) backing: Backing,
    pub(crate) indices: Vec<String>,
}

/// Refuses data streams while a node of `cluster` runs a release that does not know them.
///
/// # Errors
///
/// `illegal_argument_exception` naming the release every node needs.
pub(crate) fn check_nodes(cluster: Option<&Cluster>) -> Result<(), IndexError> {
    all_have(cluster, SINCE, "use data streams")
}

fn all_have(cluster: Option<&Cluster>, since: (u64, u64), to: &str) -> Result<(), IndexError> {
    if cluster.is_none_or(|cluster| cluster.state().all_have(since)) {
        return Ok(());
    }
    Err(IndexError::illegal_argument(format!(
        "every node must run Edgewit {}.{}.0 or later to {to}",
        since.0, since.1
    )))
}

/// Handles `PUT /_data_stream/{name}`: creates the data stream and its first backing index, as the index template
/// that matches its name describes it.
///
/// # Errors
///
/// 400 for a name OpenSearch refuses, an existing data stream, or no matching template with `data_stream`; 500 when an
/// index or alias has the name.
#[utoipa::path(
    put,
    path = "/_data_stream/{name}",
    params(("name" = String, Path, description = "The data stream's name.")),
    responses((status = 200, description = "The data stream was created.", content_type = "application/json"))
)]
pub async fn put(
    State(engine): State<Arc<Engine>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Params,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let adopts = cluster.is_some() && headers.contains_key(ADOPT);
    blocking(move || {
        check_nodes(cluster.as_deref())?;
        if adopts {
            let adopted: Adopted = serde_json::from_slice(&body)
                .map_err(|err| IndexError::parse(format!("cannot restore a data stream: {err}")))?;
            return engine.catalog().adopt(&adopted.backing, &adopted.indices);
        }
        engine.create_index(&engine.new_data_stream(&name)?)
    })
    .await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `GET /_data_stream`: every data stream.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_data_stream",
    responses((status = 200, description = "`data_streams`: every data stream.", content_type = "application/json"))
)]
pub async fn get_all(
    engine: State<Arc<Engine>>,
    cluster: State<Option<Arc<Cluster>>>,
    uri: Uri,
    query: Params,
) -> Result<Response, Response> {
    list(engine, cluster, None, uri, query).await
}

/// Handles `GET /_data_stream/{name}`: `name` is a comma list of names and `*` globs.
///
/// # Errors
///
/// 400 for an unrecognized parameter, 404 for a missing name.
#[utoipa::path(
    get,
    path = "/_data_stream/{name}",
    params(("name" = String, Path, description = "Data stream names or `*` globs.")),
    responses((status = 200, description = "`data_streams`: the matching data streams.", content_type = "application/json"))
)]
pub async fn get(
    engine: State<Arc<Engine>>,
    cluster: State<Option<Arc<Cluster>>>,
    Path(name): Path<String>,
    uri: Uri,
    query: Params,
) -> Result<Response, Response> {
    list(engine, cluster, Some(name), uri, query).await
}

async fn list(
    State(engine): State<Arc<Engine>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    names: Option<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let shown = blocking(move || {
        let streams = engine.catalog().streams(names.as_deref())?;
        streams
            .iter()
            .map(|stream| describe(&engine, cluster.as_deref(), stream))
            .collect::<Result<Vec<Value>, IndexError>>()
    })
    .await?;
    Ok(render::json(&json!({ "data_streams": shown }), pretty))
}

/// A data stream as `GET /_data_stream` shows it; `template` only while one matches.
fn describe(
    engine: &Engine,
    cluster: Option<&Cluster>,
    stream: &Stream,
) -> Result<Value, IndexError> {
    let health = Health::of_some(engine, cluster, &stream.indices);
    let indices: Vec<Value> = stream
        .indices
        .iter()
        .map(|meta| json!({"index_name": meta.name, "index_uuid": meta.uuid}))
        .collect();
    let mut shown = json!({
        "name": stream.name,
        "timestamp_field": {"name": stream.timestamp_field},
        "indices": indices,
        "generation": stream.generation(),
        "status": health.status.as_str().to_uppercase(),
    });
    if let Some((template, _)) = engine.templates().matching(&stream.name, false)? {
        shown["template"] = template.into();
    }
    Ok(shown)
}

/// Handles `DELETE /_data_stream/{name}`: deletes the data streams that `name`, a comma list of names and `*` globs,
/// matches, with their backing indices. A name that matches none is no error, as in OpenSearch.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    delete,
    path = "/_data_stream/{name}",
    params(("name" = String, Path, description = "Data stream names or `*` globs.")),
    responses((status = 200, description = "The data streams were deleted.", content_type = "application/json"))
)]
pub async fn delete(
    State(engine): State<Arc<Engine>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    blocking(move || engine.delete_streams(&name)).await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `POST /_data_stream/_modify`: existing indices become backing indices of a data stream, or stop being some.
///
/// # Errors
///
/// 400 for a body without actions, and for an action that cannot be done; then none is.
#[utoipa::path(
    post,
    path = "/_data_stream/_modify",
    request_body(content = String, description = "`actions`: a list of `add_backing_index` and `remove_backing_index`, each with a `data_stream` and an `index`.", content_type = "application/json"),
    responses((status = 200, description = "Every action was applied.", content_type = "application/json"))
)]
pub async fn modify(
    State(engine): State<Arc<Engine>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["timeout", "cluster_manager_timeout"])?;
    let pretty = render::is_pretty(&query)?;
    params::time_value(&query, "timeout")?;
    blocking(move || {
        let changes = modify::parse(&body)?;
        all_have(
            cluster.as_deref(),
            modify::SINCE,
            "change the indices of a data stream",
        )?;
        engine.catalog().modify_streams(&changes)
    })
    .await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// The mappings of `meta` as the mapping APIs show them: a backing index has OpenSearch's `_data_stream_timestamp`,
/// which names the timestamp field unless it is `@timestamp`.
pub(crate) fn mappings(meta: &IndexMeta) -> Value {
    let mut mappings = meta.mappings.render();
    if let Some(backing) = &meta.data_stream {
        let mut timestamp = json!({"enabled": true});
        if backing.timestamp_field != edgewit_core::data_stream::TIMESTAMP {
            timestamp["timestamp_field"] = json!({"name": backing.timestamp_field});
        }
        mappings["_data_stream_timestamp"] = timestamp;
    }
    mappings
}

/// `meta` as `GET /{index}` shows it: a backing index names its data stream.
pub(crate) fn index(meta: &IndexMeta) -> Value {
    let mut shown = edgewit_core::render::index(meta);
    if let Some(stream) = meta.stream() {
        shown["mappings"] = mappings(meta);
        shown["data_stream"] = stream.into();
    }
    shown
}

/// The routes of data streams.
pub(crate) fn routes(
    router: utoipa_axum::router::OpenApiRouter<AppState>,
) -> utoipa_axum::router::OpenApiRouter<AppState> {
    use axum::http::Method;
    use utoipa_axum::routes;
    router
        .routes(documented(&[Method::GET], routes!(get_all)))
        .routes(documented(
            &[Method::DELETE, Method::GET, Method::PUT],
            routes!(get, put, delete),
        ))
        .routes(documented(&[Method::POST], routes!(modify)))
        .routes(documented(&[Method::GET], routes!(stats::all)))
        .routes(documented(&[Method::GET], routes!(stats::some)))
}

/// Makes the restored `indices` backing indices again, by the cluster manager in a cluster.
///
/// # Errors
///
/// Those of [`edgewit_core::catalog::Catalog::adopt`], or the manager's refusal.
pub(crate) fn adopt(
    engine: &Engine,
    backing: Backing,
    indices: Vec<String>,
) -> Result<(), IndexError> {
    let Some(peers) = engine.peers() else {
        return engine.catalog().adopt(&backing, &indices);
    };
    let name = backing.stream.clone();
    let body = serde_json::to_vec(&Adopted { backing, indices }).map_err(std::io::Error::other)?;
    peers
        .adopt_stream(&name, body)
        .map_err(|reason| std::io::Error::other(reason).into())
}
