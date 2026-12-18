//! `GET /_cat/templates[/{name}]`: the index templates, one row each.
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-templates/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{engine::Engine, template::IndexTemplate};

use super::{PARAMS, answer};
use crate::{indices::blocking, params};

/// `_cat/templates`' columns, in OpenSearch's order.
const COLUMNS: [&str; 5] = ["name", "index_patterns", "order", "version", "composed_of"];

/// Handles `GET /_cat/templates`: every index template.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a bad `format`, `v`, `h` or `?pretty`.
#[utoipa::path(
    get,
    path = "/_cat/templates",
    responses((status = 200, description = "Every index template, one row each."))
)]
pub async fn all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    templates(engine, None, &uri, &query).await
}

/// Handles `GET /_cat/templates/{name}`: the templates a name or `*` pattern matches; none is an empty list.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_cat/templates/{name}",
    params(("name" = String, Path, description = "A template name or `*` pattern.")),
    responses((status = 200, description = "The matching templates, one row each."))
)]
pub async fn some(
    State(engine): State<Arc<Engine>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    templates(engine, Some(name), &uri, &query).await
}

async fn templates(
    engine: Arc<Engine>,
    pattern: Option<String>,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    let mut rows: Vec<(String, IndexTemplate)> =
        blocking(move || engine.templates().get(None)).await?;
    rows.retain(|(name, _)| {
        pattern
            .as_deref()
            .is_none_or(|pattern| edgewit_core::catalog::glob_matches(pattern, name))
    });
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    answer(
        query,
        "templates",
        &COLUMNS,
        &rows,
        |(name, template), column| match column {
            "name" => Some(name.clone()),
            "index_patterns" => Some(format!("[{}]", template.index_patterns.join(", "))),
            "order" => Some(template.priority.unwrap_or(0).to_string()),
            "version" => template.version.map(|version| version.to_string()),
            _ => Some("[]".to_owned()),
        },
    )
}
