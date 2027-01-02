//! `GET /_edgewit/openapi.json` and `GET /_edgewit/docs`: Edgewit describes itself (spec §5, ADR 0004).
//!
//! The document is generated from the routes registered in [`crate::documented_routes`]. The docs page is Swagger UI,
//! served from assets bundled in the binary, so it works without internet access.

use std::sync::{Arc, LazyLock};

use axum::{
    extract::{Path, Query},
    http::{Method, Uri, header::CONTENT_TYPE},
    response::{Html, IntoResponse, Response},
};
use serde_json::Value;
use utoipa::OpenApi;
use utoipa_swagger_ui::Config;

use crate::{error, params, render};

/// The top-level fields of the document. The paths come from the routes.
#[derive(OpenApi)]
#[openapi(info(
    title = "Edgewit",
    description = "OpenSearch-compatible search for the edge."
))]
pub struct ApiDoc;

/// The docs page. Asset URLs are root-relative, so they resolve the same with or without a trailing slash.
const PAGE: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Edgewit API reference</title>
<link rel="stylesheet" href="/_edgewit/docs/swagger-ui.css">
</head>
<body>
<div id="swagger-ui"></div>
<script src="/_edgewit/docs/swagger-ui-bundle.js"></script>
<script>SwaggerUIBundle({ url: "/_edgewit/openapi.json", dom_id: "#swagger-ui" });</script>
</body>
</html>
"##;

/// Handles `GET /_edgewit/openapi.json`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or when `?pretty` is not a boolean.
#[utoipa::path(
    get,
    path = "/_edgewit/openapi.json",
    responses((status = 200, description = "This OpenAPI 3.1 document.", content_type = "application/json"))
)]
pub async fn document(
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    static DOCUMENT: LazyLock<Value> = LazyLock::new(|| {
        let mut document = crate::documented_routes().into_openapi();
        // The rest of a path is `{*path}` in a route. OpenAPI has no sign for it.
        let paths = std::mem::take(&mut document.paths.paths).into_iter();
        document.paths.paths = paths
            .map(|(path, item)| (path.replace("{*", "{"), item))
            .collect();
        serde_json::to_value(document).expect("the OpenAPI document serializes")
    });
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    Ok(render::json(&DOCUMENT, pretty))
}

/// Handles `GET /_edgewit/docs`: the interactive API reference.
///
/// # Errors
///
/// A 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_edgewit/docs",
    responses((status = 200, description = "The interactive API reference.", content_type = "text/html"))
)]
pub async fn docs(
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Html<&'static str>, Response> {
    params::check(&uri, &query, &[])?;
    Ok(Html(PAGE))
}

/// Handles `GET /_edgewit/docs/{file}`: a bundled Swagger UI asset. Not listed in the document.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, or the unknown-route error when there is no such asset.
pub async fn asset(
    method: Method,
    uri: Uri,
    Path(file): Path<String>,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    static CONFIG: LazyLock<Arc<Config<'static>>> =
        LazyLock::new(|| Arc::new(Config::from("/_edgewit/openapi.json")));
    params::check(&uri, &query, &[])?;
    // `serve` errs only when the config fails to serialize; treat that like a missing file.
    let found = utoipa_swagger_ui::serve(&file, CONFIG.clone())
        .ok()
        .flatten();
    match found {
        Some(asset) => Ok(([(CONTENT_TYPE, asset.content_type)], asset.bytes).into_response()),
        None => Err(error::no_handler(method, uri).await.into_response()),
    }
}
