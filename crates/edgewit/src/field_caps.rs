//! `GET` and `POST /_field_caps` and `/{index}/_field_caps`: each field's type, and whether it is searchable and
//! aggregatable, across indices (spec §4, M11). Grafana's OpenSearch data source checks its connection with it. Fields
//! that the user's field-level security hides are left out.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/field-caps/>

use std::sync::Arc;

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{catalog::IndexMeta, error::IndexError, restrict, search::request};

use crate::{
    error::OpenSearchError,
    index_options::{Closed, available_or_none},
    indices::{blocking, reject_path},
    params, render,
    security::{Caller, restrictions::Reader},
    state::AppState,
};

mod filter;

const PARAMS: &[&str] = &[
    "fields",
    "include_unmapped",
    "ignore_unavailable",
    "allow_no_indices",
    "expand_wildcards",
];

/// Handles `GET /_field_caps`: the matching fields of every index.
///
/// # Errors
///
/// As [`get`].
#[utoipa::path(
    get,
    path = "/_field_caps",
    params(("fields" = String, Query, description = "A comma list of field names or `*` wildcards.")),
    responses((status = 200, description = "Each matching field's capabilities, by type.", content_type = "application/json"))
)]
pub async fn get_all(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    field_caps(state, reader, "*".to_owned(), &uri, &query, &body).await
}

/// Handles `POST /_field_caps`, as `GET`.
///
/// # Errors
///
/// As [`get`].
#[utoipa::path(
    post,
    path = "/_field_caps",
    params(("fields" = String, Query, description = "A comma list of field names or `*` wildcards.")),
    responses((status = 200, description = "Each matching field's capabilities, by type.", content_type = "application/json"))
)]
pub async fn post_all(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    field_caps(state, reader, "*".to_owned(), &uri, &query, &body).await
}

/// Handles `GET /{index}/_field_caps`: the fields whose full dotted names match `fields`, in the resolved indices.
/// A field of more than one type lists the indices of each; with `include_unmapped`, the indices without it are
/// listed under `unmapped`. Metadata fields such as `_id` match like any other.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a missing `fields`, a non-boolean flag, or a body with anything
/// but an `index_filter`; a 404 when a concrete name does not exist, unless `ignore_unavailable`.
#[utoipa::path(
    get,
    path = "/{index}/_field_caps",
    params(
        ("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`."),
        ("fields" = String, Query, description = "A comma list of field names or `*` wildcards."),
    ),
    responses((status = 200, description = "Each matching field's capabilities, by type.", content_type = "application/json"))
)]
pub async fn get(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    let reader = Reader::new(caller.as_deref());
    field_caps(state, reader, index, &uri, &query, &body).await
}

/// Handles `POST /{index}/_field_caps`, as `GET`.
///
/// # Errors
///
/// As [`get`].
#[utoipa::path(
    post,
    path = "/{index}/_field_caps",
    params(
        ("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`."),
        ("fields" = String, Query, description = "A comma list of field names or `*` wildcards."),
    ),
    responses((status = 200, description = "Each matching field's capabilities, by type.", content_type = "application/json"))
)]
pub async fn post(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    let reader = Reader::new(caller.as_deref());
    field_caps(state, reader, index, &uri, &query, &body).await
}

async fn field_caps(
    state: AppState,
    reader: Reader,
    index: String,
    uri: &Uri,
    query: &[(String, String)],
    body: &[u8],
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    let pretty = render::is_pretty(query)?;
    let unmapped = params::boolean(query, "include_unmapped")?.unwrap_or(false);
    let catalog = Arc::clone(state.engine.catalog());
    let index = available_or_none(&catalog, query, &index, Closed::LeftOut)?;
    let fields: Vec<String> = query
        .iter()
        .filter(|(name, _)| name == "fields")
        .flat_map(|(_, value)| value.split(','))
        .map(str::trim)
        .filter(|field| !field.is_empty())
        .map(str::to_owned)
        .collect();
    if fields.is_empty() {
        return Err(
            OpenSearchError::illegal_argument("specified fields can't be null or empty").into(),
        );
    }
    let sent = request::body(body).map_err(OpenSearchError::from)?;
    let filter =
        request::only_query("index_filter", sent.as_ref()).map_err(OpenSearchError::from)?;
    let read = reader.clone();
    let mut indices = blocking(move || {
        let names = catalog.resolve(&index)?;
        let metas = names.iter().filter_map(|name| catalog.get(name));
        let metas: Vec<IndexMeta> = metas.filter(|meta| !meta.closed).collect();
        let restrictions = read.restrictions(&metas)?;
        Ok::<_, IndexError>(
            metas
                .into_iter()
                .map(|meta| restrict::restrict_meta(meta, &restrictions))
                .collect::<Vec<_>>(),
        )
    })
    .await?;
    if let Some(filter) = filter {
        indices = filter::matching(&state, &reader, indices, &filter).await;
    }
    let patterns: Vec<&str> = fields.iter().map(String::as_str).collect();
    Ok(render::json(
        &edgewit_core::field_caps::render(&indices, &patterns, unmapped),
        pretty,
    ))
}
