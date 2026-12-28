//! `PUT /{index}` for one exact name; `GET`, `HEAD` and `DELETE /{index}` for a multi-target expression (ADR 0005).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-index/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/exists/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/delete-index/>

use std::sync::Arc;

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    catalog::Catalog,
    engine::{Engine, index_from},
    error::IndexError,
};
use serde_json::{Map, json};

use crate::{
    cluster::Cluster,
    data_streams,
    error::{self, OpenSearchError},
    index_options::{self, Closed},
    params, render,
    security::{Caller, restrictions::Reader},
    settings::{GET_PARAMS, as_asked},
};

/// Accepted and ignored (ADR 0002): a single node has no cluster manager to wait for.
const DELETE_PARAMS: &[&str] = &["timeout", "cluster_manager_timeout"];

/// Accepted and ignored (ADR 0002): a single node has no shards to wait for.
const CREATE_PARAMS: &[&str] = &[
    "timeout",
    "cluster_manager_timeout",
    "wait_for_active_shards",
];

/// Handles `PUT /{index}`. The 200 is sent only after the catalog commit returned. The body's `settings`,
/// `mappings` and `aliases` are read; a refused body creates nothing.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a non-boolean `?pretty`, a refused body or an existing index; a 500 when the
/// commit fails.
#[utoipa::path(
    put,
    path = "/{index}",
    params(("index" = String, Path, description = "The name of the index to create.")),
    responses((status = 200, description = "The index was created.", content_type = "application/json"))
)]
pub async fn create(
    State(engine): State<Arc<Engine>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Response> {
    edgewit_core::name::validate(&index).map_err(OpenSearchError::from)?;
    params::check(&uri, &query, CREATE_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let answer = json!({ "acknowledged": true, "shards_acknowledged": true, "index": index });
    let as_is = cluster.is_some() && headers.contains_key(data_streams::ADOPT);
    blocking(move || {
        if as_is {
            return create_as_is(&engine, &index, &body);
        }
        create_index(&engine, &index, &body)
    })
    .await?;
    Ok(render::json(&answer, pretty))
}

/// Creates index `name` from a create body, with the matching index template under it (T-149).
///
/// # Errors
///
/// Those of [`Engine::new_index`] and [`Catalog::create`].
pub(crate) fn create_index(engine: &Engine, name: &str, body: &[u8]) -> Result<(), IndexError> {
    engine.create_index(&engine.new_index(name, body)?)
}

/// [`create_index`] without a template's part.
///
/// # Errors
///
/// Those of [`index_from`] and [`Catalog::create`].
pub(crate) fn create_as_is(engine: &Engine, name: &str, body: &[u8]) -> Result<(), IndexError> {
    engine.create_index(&index_from(name, body)?)
}

/// Handles `GET /{index}`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or a non-boolean `?pretty`; a 404 when a concrete name does not exist.
#[utoipa::path(
    get,
    path = "/{index}",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses((status = 200, description = "The indices' aliases, mappings and settings.", content_type = "application/json"))
)]
pub async fn get(
    State(catalog): State<Arc<Catalog>>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    params::check(&uri, &query, &[GET_PARAMS, index_options::PARAMS].concat())?;
    let pretty = render::is_pretty(&query)?;
    let flat = params::boolean(&query, "flat_settings")?.unwrap_or(false);
    let with_defaults = params::boolean(&query, "include_defaults")?.unwrap_or(false);
    let reader = Reader::new(caller.as_deref());
    let indices = index_options::metadata(catalog, reader, &query, &index).await?;

    let body: Map<_, _> = indices
        .iter()
        .map(|meta| {
            let mut shown = data_streams::index(meta);
            as_asked(&mut shown, flat, with_defaults);
            (meta.name.clone(), shown)
        })
        .collect();
    Ok(render::json(&body.into(), pretty))
}

/// Handles `DELETE /{index}`: every resolved index goes in one catalog commit, and the 200 is sent only after it;
/// their documents go after it (ADR 0006).
/// A wildcard or `_all` may delete every index, unless `action.destructive_requires_name` is on ([`crate::guards`]).
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a non-boolean `?pretty` or an index defined by a file (spec §6, Q9); a 404
/// when a concrete name does not exist. On either nothing is deleted. A 500 when the commit fails.
#[utoipa::path(
    delete,
    path = "/{index}",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses(
        (status = 200, description = "The indices were deleted.", content_type = "application/json"),
        (status = 400, description = "A resolved index is defined by a file in `index_definitions_dir`; nothing was deleted."),
        (status = 404, description = "A concrete name does not exist; nothing was deleted."),
    )
)]
pub async fn delete(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    reject_path(&Method::DELETE, uri.path(), &index)?;
    params::check(
        &uri,
        &query,
        &[DELETE_PARAMS, index_options::OPTIONS].concat(),
    )?;
    let pretty = render::is_pretty(&query)?;
    let index = index_options::available_or_none(engine.catalog(), &query, &index, Closed::Kept)?;
    blocking(move || engine.delete_indices(&index)).await?;
    Ok(render::json(&json!({ "acknowledged": true }), pretty))
}

/// Handles `HEAD /{index}` with the same resolver as GET: a wildcard that matches nothing is not missing.
/// Every answer has an empty body, errors included.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or a non-boolean `?pretty`; a 404 when a concrete name does not exist.
#[utoipa::path(
    head,
    path = "/{index}",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses(
        (status = 200, description = "Every concrete name in the expression exists.", content_type = "application/json"),
        (status = 400, description = "An unrecognized parameter, a non-boolean `pretty` or an invalid name such as `_all` in a comma list."),
        (status = 404, description = "A concrete name does not exist."),
    )
)]
pub async fn head(
    State(catalog): State<Arc<Catalog>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let path = uri.path();
    if reject_path(&Method::HEAD, path, &index).is_err()
        || (path.starts_with("/_") && index != "_all")
        || params::check(&uri, &query, &[GET_PARAMS, index_options::PARAMS].concat()).is_err()
        || render::is_pretty(&query).is_err()
    {
        return Err(bodiless(StatusCode::BAD_REQUEST, "application/json"));
    }
    match index_options::metadata(catalog, Reader::new(None), &query, &index).await {
        Ok(_) => Ok(bodiless(StatusCode::OK, "application/json; charset=UTF-8")),
        Err(error) => Err(bodiless(error.status(), "application/json")),
    }
}

/// HEAD answers keep the content type OpenSearch 3.10.1 sends for each status, without the body.
pub(crate) fn bodiless(status: StatusCode, content_type: &'static str) -> Response {
    (status, [(header::CONTENT_TYPE, content_type)]).into_response()
}

/// Answers OpenSearch's "no handler found" (echoing the raw path) when the index expression, as decoded from the
/// path, holds a character no index name or expression can: a quote, a backslash or whitespace. Percent-encoded
/// names are otherwise decoded like OpenSearch does (`/%C3%A9` is the index `é`, #108).
pub(crate) fn reject_path(method: &Method, path: &str, index: &str) -> Result<(), Response> {
    if index.contains(['"', '\'', '\\']) || index.contains(char::is_whitespace) {
        Err(error::no_handler_sync(
            method,
            &Uri::builder().path_and_query(path).build().unwrap(),
        )
        .into())
    } else {
        Ok(())
    }
}

/// Runs a catalog call off the runtime threads, since a change holds the catalog lock through an fsync (ADR 0005), with
/// the request's audit scope (ADR 0076).
pub(crate) async fn blocking<T: Send + 'static>(
    call: impl FnOnce() -> Result<T, IndexError> + Send + 'static,
) -> Result<T, OpenSearchError> {
    match tokio::task::spawn_blocking(crate::security::audit::carried(call)).await {
        Ok(result) => result.map_err(OpenSearchError::from),
        Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
    }
}
