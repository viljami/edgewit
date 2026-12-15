//! `GET /_cat/indices` and `GET /_cat/indices/{index}`: OpenSearch's index list, as JSON or as a text table.
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-indices/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{Uri, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use edgewit_core::{catalog::IndexMeta, engine::Engine};
use serde_json::{Map, Value};

use crate::{error::OpenSearchError, indices::blocking, params, render};

const PARAMS: &[&str] = &["format", "v", "h"];

/// Every column, in OpenSearch's order.
const COLUMNS: [&str; 10] = [
    "health",
    "status",
    "index",
    "uuid",
    "pri",
    "rep",
    "docs.count",
    "docs.deleted",
    "store.size",
    "pri.store.size",
];

/// Handles `GET /_cat/indices`: every index.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a bad `format`, `v`, `h` or `?pretty`.
#[utoipa::path(
    get,
    path = "/_cat/indices",
    responses((status = 200, description = "Every index, as a text table or a JSON array (`?format=json`)."))
)]
pub async fn all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    indices(engine, "_all".to_owned(), &uri, &query).await
}

/// Handles `GET /_cat/indices/{index}`: the indices a multi-target expression resolves to.
///
/// # Errors
///
/// As [`all`], and a 404 when a concrete name does not exist.
#[utoipa::path(
    get,
    path = "/_cat/indices/{index}",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses(
        (status = 200, description = "The indices, as a text table or a JSON array (`?format=json`)."),
        (status = 404, description = "A concrete name does not exist."),
    )
)]
pub async fn some(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    indices(engine, index, &uri, &query).await
}

/// How the answer is rendered.
enum Format {
    Text { header: bool },
    Json { pretty: bool },
}

/// An index and how many documents its last refresh made searchable.
struct Row {
    meta: IndexMeta,
    docs: u64,
}

async fn indices(
    engine: Arc<Engine>,
    expr: String,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    let format = format(query)?;
    let columns = columns(params::last(query, "h"))?;
    let indices = blocking(move || rows(&engine, &expr)).await?;
    let rows: Vec<Vec<String>> = indices
        .iter()
        .map(|row| columns.iter().map(|column| cell(row, column)).collect())
        .collect();
    Ok(match format {
        Format::Json { pretty } => render::json(&json_rows(&columns, &rows), pretty),
        Format::Text { header } => text(&columns, &rows, header),
    })
}

/// The indices `expr` resolves to, with their searchable document counts. While recovery replays the shards, the
/// catalog alone answers and every count is zero.
fn rows(engine: &Engine, expr: &str) -> Result<Vec<Row>, edgewit_core::error::IndexError> {
    if !engine.is_recovered() {
        let catalog = engine.catalog();
        return Ok(catalog
            .resolve(expr)?
            .iter()
            .filter_map(|name| catalog.get(name))
            .map(|meta| Row { meta, docs: 0 })
            .collect());
    }
    Ok(engine
        .targets(expr)?
        .into_iter()
        .map(|(meta, shard)| Row {
            meta,
            docs: shard.searcher().num_docs(),
        })
        .collect())
}

fn format(query: &[(String, String)]) -> Result<Format, Response> {
    let pretty = render::is_pretty(query)?;
    match params::last(query, "format") {
        None | Some("text") => Ok(Format::Text {
            header: params::boolean(query, "v")?.unwrap_or(false),
        }),
        Some("json") => Ok(Format::Json { pretty }),
        Some(other) => Err(OpenSearchError::illegal_argument(format!(
            "Edgewit supports format [text] and [json] for _cat APIs, got [{other}]"
        ))
        .into()),
    }
}

/// The columns `h` selects, in its order; all of them without `h`.
fn columns(selected: Option<&str>) -> Result<Vec<&'static str>, OpenSearchError> {
    let Some(selected) = selected else {
        return Ok(COLUMNS.to_vec());
    };
    selected
        .split(',')
        .map(|name| {
            COLUMNS
                .iter()
                .find(|column| **column == name)
                .copied()
                .ok_or_else(|| {
                    OpenSearchError::illegal_argument(format!(
                        "Edgewit does not support _cat/indices column [{name}]"
                    ))
                })
        })
        .collect()
}

/// One cell. Every index has one green, open primary; deleted documents and sizes stay zero.
fn cell(Row { meta, docs }: &Row, column: &str) -> String {
    match column {
        "health" => "green".to_owned(),
        "status" => "open".to_owned(),
        "index" => meta.name.clone(),
        "uuid" => meta.uuid.clone(),
        "pri" => "1".to_owned(),
        "rep" => meta.settings.number_of_replicas.to_string(),
        "docs.count" => docs.to_string(),
        "store.size" | "pri.store.size" => "0b".to_owned(),
        _ => "0".to_owned(),
    }
}

fn json_rows(columns: &[&str], rows: &[Vec<String>]) -> Value {
    rows.iter()
        .map(|row| {
            let object: Map<String, Value> = columns
                .iter()
                .zip(row)
                .map(|(column, value)| ((*column).to_owned(), value.as_str().into()))
                .collect();
            Value::Object(object)
        })
        .collect()
}

/// OpenSearch's text table: columns padded to their widest cell and joined by one space, one line per row, and a
/// header line first with `v`.
fn text(columns: &[&str], rows: &[Vec<String>], header: bool) -> Response {
    let head: Vec<String> = columns.iter().map(|column| (*column).to_owned()).collect();
    let lines: Vec<&Vec<String>> = header.then_some(&head).into_iter().chain(rows).collect();
    let widths: Vec<usize> = (0..columns.len())
        .map(|at| lines.iter().map(|line| line[at].len()).max().unwrap_or(0))
        .collect();
    let mut body = String::new();
    for line in lines {
        let cells: Vec<String> = line
            .iter()
            .zip(&widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect();
        body.push_str(cells.join(" ").trim_end());
        body.push('\n');
    }
    ([(CONTENT_TYPE, "text/plain; charset=UTF-8")], body).into_response()
}

#[cfg(test)]
mod tests;
