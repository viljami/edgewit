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
use edgewit_core::{
    catalog::{Catalog, IndexMeta},
    error::{ErrorKind, IndexError},
    restrict,
};
use serde_json::Value;

use crate::{
    error::OpenSearchError,
    indices::{blocking, reject_path},
    params, render,
    security::{Caller, restrictions::Reader},
};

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
    State(catalog): State<Arc<Catalog>>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    field_caps(catalog, reader, "*".to_owned(), &uri, &query, &body).await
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
    State(catalog): State<Arc<Catalog>>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    field_caps(catalog, reader, "*".to_owned(), &uri, &query, &body).await
}

/// Handles `GET /{index}/_field_caps`: the fields whose full dotted names match `fields`, in the resolved indices.
/// A field of more than one type lists the indices of each; with `include_unmapped`, the indices without it are
/// listed under `unmapped`. Metadata fields such as `_id` match like any other.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a missing `fields`, a non-boolean flag or a request body (Edgewit has no
/// `index_filter`); a 404 when a concrete name does not exist, unless `ignore_unavailable`.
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
    State(catalog): State<Arc<Catalog>>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    let reader = Reader::new(caller.as_deref());
    field_caps(catalog, reader, index, &uri, &query, &body).await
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
    State(catalog): State<Arc<Catalog>>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    let reader = Reader::new(caller.as_deref());
    field_caps(catalog, reader, index, &uri, &query, &body).await
}

async fn field_caps(
    catalog: Arc<Catalog>,
    reader: Reader,
    index: String,
    uri: &Uri,
    query: &[(String, String)],
    body: &[u8],
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    let pretty = render::is_pretty(query)?;
    let unmapped = params::boolean(query, "include_unmapped")?.unwrap_or(false);
    let lenient = params::boolean(query, "ignore_unavailable")?.unwrap_or(false);
    params::boolean(query, "allow_no_indices")?;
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
    if !body_is_empty(body) {
        return Err(OpenSearchError::illegal_argument(
            "[index_filter] is not supported by Edgewit; send no request body",
        )
        .into());
    }
    let indices = blocking(move || {
        let names = if lenient {
            let mut names = Vec::new();
            for part in index.split(',') {
                match catalog.resolve(part) {
                    Ok(found) => names.extend(found),
                    Err(err) if err.kind == ErrorKind::IndexNotFoundException => {}
                    Err(err) => return Err(err),
                }
            }
            names.sort_unstable();
            names.dedup();
            names
        } else {
            catalog.resolve(&index)?
        };
        let metas: Vec<IndexMeta> = names.iter().filter_map(|name| catalog.get(name)).collect();
        let restrictions = reader.restrictions(&metas)?;
        Ok::<_, IndexError>(
            metas
                .into_iter()
                .map(|meta| restrict::restrict_meta(meta, &restrictions))
                .collect::<Vec<_>>(),
        )
    })
    .await?;
    let patterns: Vec<&str> = fields.iter().map(String::as_str).collect();
    Ok(render::json(
        &edgewit_core::field_caps::render(&indices, &patterns, unmapped),
        pretty,
    ))
}

/// Whether a body says nothing: empty, whitespace or `{}`.
fn body_is_empty(body: &[u8]) -> bool {
    body.iter().all(u8::is_ascii_whitespace)
        || serde_json::from_slice::<Value>(body)
            .is_ok_and(|value| value.as_object().is_some_and(serde_json::Map::is_empty))
}
