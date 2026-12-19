//! `GET|POST /_plugins/_sql` (ADR 0046): a `SELECT` statement, run as a search and answered as OpenSearch's SQL
//! plugin answers it, in `jdbc` (the default), `csv` or `raw`.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/sql-ppl-api/>

use axum::{
    Extension,
    body::Bytes,
    extract::{Query, State},
    http::{StatusCode, Uri, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    error::IndexError,
    mapping::Mappings,
    search,
    sql::{
        SqlError, dsl,
        format::{self, Format},
        parser::{self, Select},
        rows::{self, Column},
    },
};
use serde_json::Value;

use crate::{
    error::OpenSearchError,
    indices::blocking,
    params,
    search::{Searched, answer},
    security::{
        Caller,
        restrictions::{self, Reader},
    },
    state::AppState,
};

const PARAMS: &[&str] = &["format", "sanitize"];

type Params = Query<Vec<(String, String)>>;

/// Handles `POST /_plugins/_sql`.
///
/// # Errors
///
/// The SQL plugin's errors: 400 for a statement that does not parse or names unknown fields, 404 for a missing
/// index.
#[utoipa::path(
    post,
    path = "/_plugins/_sql",
    responses((status = 200, description = "The statement's columns and rows."))
)]
pub async fn post(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    run(state, reader, &uri, &query, &body).await
}

/// Handles `GET /_plugins/_sql`, as `POST`.
///
/// # Errors
///
/// As [`post`].
#[utoipa::path(
    get,
    path = "/_plugins/_sql",
    responses((status = 200, description = "The statement's columns and rows."))
)]
pub async fn get(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    run(state, reader, &uri, &query, &body).await
}

async fn run(
    state: AppState,
    reader: Reader,
    uri: &Uri,
    query: &[(String, String)],
    body: &[u8],
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    let sanitize = params::boolean(query, "sanitize")?.unwrap_or(true);
    let format = Format::named(params::last(query, "format")).map_err(|error| refused(&error))?;
    let statement = statement(body).map_err(|error| refused(&error))?;
    if state.cluster.is_some() {
        return Err(refused(&SqlError::unsupported("SQL in a cluster")));
    }
    let select = parser::parse(&statement).map_err(|error| refused(&error))?;
    let engine = state.engine;
    let (columns, rows) = blocking(move || Ok(execute(&engine, &reader, &select)))
        .await?
        .map_err(|error| refused(&error))?;
    Ok(match format {
        Format::Jdbc => {
            let answer = format::jdbc(&columns, rows);
            (
                [(CONTENT_TYPE, "application/json; charset=UTF-8")],
                format!("{answer:#}"),
            )
                .into_response()
        }
        Format::Csv => text(format::csv(&columns, &rows, sanitize)),
        Format::Raw => text(format::raw(&columns, &rows)),
    })
}

/// The statement of the body: `{"query": "..."}`.
fn statement(body: &[u8]) -> Result<String, SqlError> {
    let payload = || SqlError::illegal_argument("Failed to parse request payload");
    let parsed: Value = serde_json::from_slice(body).map_err(|_| payload())?;
    let statement = parsed
        .get("query")
        .and_then(Value::as_str)
        .ok_or_else(payload)?;
    if parsed
        .get("fetch_size")
        .and_then(Value::as_u64)
        .is_some_and(|size| size > 0)
    {
        return Err(SqlError::unsupported("Paging with [fetch_size]"));
    }
    Ok(statement.to_owned())
}

/// Runs `select` as a search on its index, as `reader` may read it.
fn execute(
    engine: &edgewit_core::engine::Engine,
    reader: &Reader,
    select: &Select,
) -> Result<(Vec<Column>, Vec<Vec<Value>>), SqlError> {
    let engine_error = |error: IndexError| {
        let status = OpenSearchError::from(error.clone()).status().as_u16();
        SqlError::engine(&error, status)
    };
    let (targets, _) =
        restrictions::targets(engine, reader, &select.index).map_err(engine_error)?;
    let mut mappings = Mappings::default();
    for (meta, _) in &targets {
        for (name, kind) in &meta.mappings.properties {
            mappings
                .properties
                .entry(name.clone())
                .or_insert_with(|| kind.clone());
        }
    }
    let columns = rows::columns(select, &mappings)?;
    let request = dsl::body(select, &mappings)?;
    let raw = request.to_string();
    let node = search::request::body(raw.as_bytes()).map_err(engine_error)?;
    let mut parsed = search::request::search(node.as_ref(), None, None).map_err(engine_error)?;
    let searched = Searched {
        index: &select.index,
        reader,
        only: None,
    };
    let answered =
        answer(engine, &searched, &mut parsed, raw.as_bytes(), None).map_err(engine_error)?;
    let rows = answered["hits"]["hits"]
        .as_array()
        .map(|hits| {
            hits.iter()
                .map(|hit| rows::row(&columns, &hit["_source"]))
                .collect()
        })
        .unwrap_or_default();
    Ok((columns, rows))
}

fn text(body: String) -> Response {
    ([(CONTENT_TYPE, "text/plain; charset=UTF-8")], body).into_response()
}

/// An error as the SQL plugin answers it.
fn refused(error: &SqlError) -> Response {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::BAD_REQUEST);
    (
        status,
        [(CONTENT_TYPE, "application/json; charset=UTF-8")],
        format!("{:#}", error.render()),
    )
        .into_response()
}
