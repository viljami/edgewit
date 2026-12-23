//! `GET /{index}/_mapping/field/{fields}`: the mapping of single fields (spec §4, ADR 0206).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-field-mapping/>

use std::sync::Arc;

use axum::{
    Extension,
    extract::{Path, Query, State},
    http::{Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use edgewit_core::{catalog::Catalog, mapping::by_field};
use serde_json::{Map, json};

use crate::{
    data_streams,
    error::OpenSearchError,
    index_options,
    indices::reject_path,
    params, render,
    security::{Caller, restrictions::Reader},
};

const DEFAULTS: &str = "include_defaults";

/// Handles `GET /{index}/_mapping/field/{fields}`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a value that is no boolean or `include_defaults=true`; a 404 when a concrete
/// name does not exist, and an empty one when no index matches.
#[utoipa::path(
    get,
    path = "/{index}/_mapping/field/{fields}",
    params(
        ("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`."),
        ("fields" = String, Path, description = "A comma list of full field names or `*` wildcards."),
    ),
    responses(
        (status = 200, description = "Each index's matching fields and their mappings.", content_type = "application/json"),
        (status = 404, description = "A concrete name does not exist, or no index matches."),
    )
)]
pub async fn get(
    State(catalog): State<Arc<Catalog>>,
    caller: Option<Extension<Caller>>,
    Path((index, fields)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    show(catalog, caller.as_deref(), &index, &fields, &uri, &query).await
}

/// Handles `GET /_mapping/field/{fields}`: the matching fields of every index.
///
/// # Errors
///
/// As [`get`].
#[utoipa::path(
    get,
    path = "/_mapping/field/{fields}",
    params(("fields" = String, Path, description = "A comma list of full field names or `*` wildcards.")),
    responses((status = 200, description = "Each index's matching fields and their mappings.", content_type = "application/json"))
)]
pub async fn get_all(
    State(catalog): State<Arc<Catalog>>,
    caller: Option<Extension<Caller>>,
    Path(fields): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    show(catalog, caller.as_deref(), "_all", &fields, &uri, &query).await
}

async fn show(
    catalog: Arc<Catalog>,
    caller: Option<&Caller>,
    index: &str,
    fields: &str,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, &[index_options::PARAMS, &[DEFAULTS]].concat())?;
    let pretty = render::is_pretty(query)?;
    if params::boolean(query, DEFAULTS)? == Some(true) {
        return Err(OpenSearchError::illegal_argument(
            "[include_defaults] is not supported by Edgewit; leave it out to get the parameters that were set",
        )
        .into());
    }
    let indices = index_options::metadata(catalog, Reader::new(caller), query, index).await?;
    let patterns: Vec<&str> = fields.split(',').collect();
    // OpenSearch asks a shard of each index, and a closed one has none to ask.
    let body: Map<_, _> = indices
        .iter()
        .filter(|meta| !meta.closed)
        .map(|meta| {
            let found = by_field::matching(&data_streams::mappings(meta), &patterns);
            (meta.name.clone(), json!({ "mappings": found }))
        })
        .collect();
    let status = if body.is_empty() {
        StatusCode::NOT_FOUND
    } else {
        StatusCode::OK
    };
    Ok((status, render::json(&body.into(), pretty)).into_response())
}
