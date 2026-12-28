//! `GET /_cat/templates[/{name}]`: the index templates, one row each.
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-templates/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{engine::Engine, error::IndexError};

use super::{columns::TEMPLATES, table::Cell};
use crate::indices::blocking;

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
    if let Some(help) = TEMPLATES.check(uri, query, &["local"])? {
        return Ok(help);
    }
    let rows = blocking(move || rows(&engine)).await?;
    let rows: Vec<Row> = rows
        .into_iter()
        .filter(|row| {
            pattern
                .as_deref()
                .is_none_or(|pattern| edgewit_core::catalog::glob_matches(pattern, &row.name))
        })
        .collect();
    TEMPLATES.answer(query, &rows, |row, column| {
        Some(match column {
            "name" => row.name.as_str().into(),
            "index_patterns" => format!("[{}]", row.index_patterns.join(", ")).into(),
            "order" => Cell::Signed(row.order),
            "version" => Cell::Signed(row.version?),
            _ => row.composed_of.into(),
        })
    })
}

struct Row {
    name: String,
    index_patterns: Vec<String>,
    order: i64,
    version: Option<i64>,
    composed_of: &'static str,
}

/// The legacy templates, and then the composable ones.
fn rows(engine: &Engine) -> Result<Vec<Row>, IndexError> {
    let legacy = engine.legacy_templates().get(None)?.into_iter();
    let legacy = legacy.map(|(name, template)| Row {
        name,
        index_patterns: template.parts.index_patterns,
        order: template.order.into(),
        version: template.version.map(Into::into),
        composed_of: "",
    });
    let signed = |number: u64| i64::try_from(number).unwrap_or(i64::MAX);
    let composable = engine.templates().get(None)?.into_iter();
    let composable = composable.map(|(name, template)| Row {
        name,
        index_patterns: template.index_patterns,
        order: template.priority.map_or(0, signed),
        version: template.version.map(signed),
        composed_of: "[]",
    });
    Ok(legacy.chain(composable).collect())
}
