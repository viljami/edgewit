//! `GET` and `PUT /{index}/_mapping` for a multi-target expression (spec §4, ADR 0005, T-60).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-mapping/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/put-mapping/>

pub mod field;

use std::sync::Arc;

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{catalog::Catalog, error::IndexError, mapping::MappingUpdate, settings::Level};
use serde_json::{Map, json};

use crate::{
    data_streams,
    error::OpenSearchError,
    index_options,
    indices::{blocking, reject_path},
    params, render,
    security::{Caller, restrictions::Reader},
};

/// `timeout` changes nothing: it is how long the other nodes have for the change.
const PUT_PARAMS: &[&str] = &["timeout", "write_index_only"];

/// Handles `GET /{index}/_mapping`: each resolved index's mappings, as `GET /{index}` shows them.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or a non-boolean `?pretty`; a 404 when a concrete name does not exist.
#[utoipa::path(
    get,
    path = "/{index}/_mapping",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses((status = 200, description = "Each index's mappings.", content_type = "application/json"))
)]
pub async fn get(
    State(catalog): State<Arc<Catalog>>,
    Path(index): Path<String>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    show(catalog, caller.as_deref(), &index, &uri, &query).await
}

/// Handles `GET /_mapping`: every index's mappings.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or a non-boolean `?pretty`.
#[utoipa::path(
    get,
    path = "/_mapping",
    responses((status = 200, description = "Each index's mappings.", content_type = "application/json"))
)]
pub async fn get_all(
    State(catalog): State<Arc<Catalog>>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    show(catalog, caller.as_deref(), "_all", &uri, &query).await
}

async fn show(
    catalog: Arc<Catalog>,
    caller: Option<&Caller>,
    index: &str,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, index_options::PARAMS)?;
    let pretty = render::is_pretty(query)?;
    let indices = index_options::metadata(catalog, Reader::new(caller), query, index).await?;

    let body: Map<_, _> = indices
        .iter()
        .map(|meta| {
            let mappings = json!({ "mappings": data_streams::mappings(meta) });
            (meta.name.clone(), mappings)
        })
        .collect();
    Ok(render::json(&body.into(), pretty))
}

/// Handles `PUT /{index}/_mapping`: merges the body into every resolved index in one catalog commit, and answers
/// only after it. A refused body or any conflict changes nothing.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a non-boolean `?pretty`, a refused body or a conflicting field; a 404 when a
/// concrete name does not exist; a 500 when the commit fails.
#[utoipa::path(
    put,
    path = "/{index}/_mapping",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses(
        (status = 200, description = "The fields were added.", content_type = "application/json"),
        (status = 400, description = "A refused body or a field that conflicts with an existing one."),
        (status = 404, description = "A concrete name does not exist; nothing was changed."),
    )
)]
pub async fn put(
    State(catalog): State<Arc<Catalog>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::PUT, uri.path(), &index)?;
    params::check(&uri, &query, &[PUT_PARAMS, index_options::OPTIONS].concat())?;
    params::time_value(&query, "timeout")?;
    let written = params::boolean(&query, "write_index_only")? == Some(true);
    let pretty = render::is_pretty(&query)?;
    let update = MappingUpdate::from_body(&body).map_err(OpenSearchError::from)?;
    let index = index_options::needed(&catalog, &query, &index)?;
    blocking(move || {
        let index = if written {
            write_indices(&catalog, &index)?
        } else {
            index
        };
        catalog.update_resolved(&index, Some(Level::MetadataWrite), |meta| {
            meta.mappings.check_nesting(&update)?;
            meta.merge_mappings(&update)
        })
    })
    .await?;
    Ok(render::json(&json!({ "acknowledged": true }), pretty))
}

/// The index that a write to each name in `index` goes to, as an expression.
fn write_indices(catalog: &Catalog, index: &str) -> Result<String, IndexError> {
    let names = index.split(',').map(|name| catalog.write_index(name));
    Ok(names.collect::<Result<Vec<_>, _>>()?.join(","))
}
