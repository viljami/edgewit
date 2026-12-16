//! `GET` and `PUT /{index}/_settings` for a multi-target expression (spec §4, ADR 0012).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-settings/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/update-settings/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{catalog::Catalog, settings::Update};
use serde_json::{Map, json};

use crate::{
    error::OpenSearchError,
    indices::{blocking, reject_path},
    params, render,
};

/// Handles `GET /{index}/_settings`: each resolved index's settings, as `GET /{index}` shows them.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or a non-boolean `?pretty`; a 404 when a concrete name does not exist.
#[utoipa::path(
    get,
    path = "/{index}/_settings",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses((status = 200, description = "Each index's settings.", content_type = "application/json"))
)]
pub async fn get(
    State(catalog): State<Arc<Catalog>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let indices = blocking(move || {
        let names = catalog.resolve(&index)?;
        Ok(names
            .iter()
            .filter_map(|name| catalog.get(name))
            .collect::<Vec<_>>())
    })
    .await?;

    let body: Map<_, _> = indices
        .iter()
        .map(|meta| {
            let settings = edgewit_core::render::index(meta)["settings"].take();
            (meta.name.clone(), json!({ "settings": settings }))
        })
        .collect();
    Ok(render::json(&body.into(), pretty))
}

/// Handles `PUT /{index}/_settings`: applies the body to every resolved index in one catalog commit, and answers
/// only after it. A refused body or setting changes nothing. A new `refresh_interval` applies from the next
/// scheduler tick, a new `data.retention` from the next sweep.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a non-boolean `?pretty`, a refused body, an unknown setting or one fixed at
/// creation; a 404 when a concrete name does not exist; a 500 when the commit fails.
#[utoipa::path(
    put,
    path = "/{index}/_settings",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses(
        (status = 200, description = "The settings were changed.", content_type = "application/json"),
        (status = 400, description = "A refused body or setting; nothing was changed."),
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
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let update = Update::from_body(&body).map_err(OpenSearchError::from)?;
    blocking(move || {
        catalog.update_resolved(&index, |meta| {
            meta.settings
                .update(&update, &meta.name, &meta.uuid, &meta.mappings)
        })
    })
    .await?;
    Ok(render::json(&json!({ "acknowledged": true }), pretty))
}
