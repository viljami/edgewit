//! The other paths of [`super::put`] and [`super::delete`] that OpenSearch has. Without an index or a name in the path the
//! body has to give it, in `index` or `alias`.

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{catalog::Catalog, engine::Engine};

use super::{Params, add};
use crate::indices::reject_path;

/// Handles `PUT /_alias`: the body names the indices and the alias.
///
/// # Errors
///
/// As `PUT /{index}/_alias/{name}`, and 400 without an index or an alias.
#[utoipa::path(
    put,
    path = "/_alias",
    responses((status = 200, description = "The alias was added.", content_type = "application/json"))
)]
pub async fn put_alone(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    add(engine, (&uri, &query), (None, None), &body).await
}

/// Handles `PUT|POST /_alias/{name}`: the body names the indices.
///
/// # Errors
///
/// As `PUT /{index}/_alias/{name}`, and 400 without an index.
#[utoipa::path(
    method(put, post),
    path = "/_alias/{name}",
    params(
        ("name" = String, Path, description = "The alias, unless the body has an `alias`."),
    ),
    responses((status = 200, description = "The alias was added.", content_type = "application/json"))
)]
pub async fn put_named(
    State(engine): State<Arc<Engine>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    add(engine, (&uri, &query), (None, Some(&name)), &body).await
}

/// Handles `PUT|POST /_aliases/{name}`: the body names the indices.
///
/// # Errors
///
/// As `PUT /{index}/_alias/{name}`, and 400 without an index.
#[utoipa::path(
    method(put, post),
    path = "/_aliases/{name}",
    params(
        ("name" = String, Path, description = "The alias, unless the body has an `alias`."),
    ),
    responses((status = 200, description = "The alias was added.", content_type = "application/json"))
)]
pub async fn put_named_plural(
    State(engine): State<Arc<Engine>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    add(engine, (&uri, &query), (None, Some(&name)), &body).await
}

/// Handles `PUT /{index}/_alias`: the body names the alias.
///
/// # Errors
///
/// As `PUT /{index}/_alias/{name}`, and 400 without an alias.
#[utoipa::path(
    put,
    path = "/{index}/_alias",
    params(
        ("index" = String, Path, description = "Index names, `*` wildcards or `_all`; those in the body go first."),
    ),
    responses((status = 200, description = "The alias was added.", content_type = "application/json"))
)]
pub async fn put_of_index(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::PUT, uri.path(), &index)?;
    add(engine, (&uri, &query), (Some(&index), None), &body).await
}

/// Handles `PUT /{index}/_aliases`: the body names the alias.
///
/// # Errors
///
/// As `PUT /{index}/_alias/{name}`, and 400 without an alias.
#[utoipa::path(
    put,
    path = "/{index}/_aliases",
    params(
        ("index" = String, Path, description = "Index names, `*` wildcards or `_all`; those in the body go first."),
    ),
    responses((status = 200, description = "The alias was added.", content_type = "application/json"))
)]
pub async fn put_of_index_plural(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::PUT, uri.path(), &index)?;
    add(engine, (&uri, &query), (Some(&index), None), &body).await
}

/// Handles `PUT|POST /{index}/_aliases/{name}`, the same as with `_alias`.
///
/// # Errors
///
/// As `PUT /{index}/_alias/{name}`.
#[utoipa::path(
    method(put, post),
    path = "/{index}/_aliases/{name}",
    params(
        ("index" = String, Path, description = "Index names, `*` wildcards or `_all`; those in the body go first."),
        ("name" = String, Path, description = "The alias, unless the body has an `alias`."),
    ),
    responses((status = 200, description = "The alias was added.", content_type = "application/json"))
)]
pub async fn put_plural(
    State(engine): State<Arc<Engine>>,
    path: Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    super::put(State(engine), path, uri, Query(query), body).await
}

/// Handles `DELETE /{index}/_aliases/{name}`, the same as with `_alias`.
///
/// # Errors
///
/// As `DELETE /{index}/_alias/{name}`.
#[utoipa::path(
    delete,
    path = "/{index}/_aliases/{name}",
    params(
        ("index" = String, Path, description = "Index names, `*` wildcards or `_all`."),
        ("name" = String, Path, description = "Alias names, `*` wildcards or `_all`."),
    ),
    responses((status = 200, description = "The aliases were removed.", content_type = "application/json"))
)]
pub async fn delete_plural(
    catalog: State<Arc<Catalog>>,
    path: Path<(String, String)>,
    uri: Uri,
    query: Params,
) -> Result<Response, Response> {
    super::delete(catalog, path, uri, query).await
}
