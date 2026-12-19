//! `GET|POST /_plugins/_sql` (ADR 0046, ADR 0047): a `SELECT`, run as searches, or `SHOW TABLES` and `DESCRIBE`,
//! answered as OpenSearch's SQL plugin answers them, in `jdbc` (the default), `csv` or `raw`.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/sql-ppl-api/>

use axum::{
    Extension,
    body::Bytes,
    extract::{Query, State},
    http::{StatusCode, Uri, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    engine::Engine,
    error::IndexError,
    mapping::Mappings,
    search,
    sql::{
        SqlError, catalog, dsl,
        format::{self, Format},
        grouped,
        parser::{self, Select, Statement},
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
    let statement = parser::parse(&statement).map_err(|error| refused(&error))?;
    let engine = state.engine;
    let cluster = state.node.cluster_name.clone();
    let (columns, rows) = blocking(move || Ok(execute(&engine, &reader, &statement, &cluster)))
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

/// Runs `statement` as `reader` may: a `SELECT` as searches on its index, `SHOW` and `DESCRIBE` from the catalog
/// of the cluster `cluster`.
fn execute(
    engine: &Engine,
    reader: &Reader,
    statement: &Statement,
    cluster: &str,
) -> Result<(Vec<Column>, Vec<Vec<Value>>), SqlError> {
    let indices = indices(engine, reader, &statement.index())?;
    match statement {
        Statement::ShowTables(_) => {
            let names = indices.into_iter().map(|(name, _)| name).collect();
            Ok((catalog::table_columns(), catalog::tables(cluster, names)))
        }
        Statement::Describe { columns, .. } => Ok((
            catalog::field_columns(),
            catalog::fields(cluster, &indices, columns.as_deref()),
        )),
        Statement::Select(select) => {
            let mut mappings = Mappings::default();
            for (_, index) in &indices {
                for (name, kind) in &index.properties {
                    mappings
                        .properties
                        .entry(name.clone())
                        .or_insert_with(|| kind.clone());
                }
            }
            let columns = rows::columns(select, &mappings)?;
            let rows = if select.is_grouped() {
                grouped_rows(engine, reader, select, &columns, &mappings)?
            } else {
                let answered = search(
                    engine,
                    reader,
                    &select.index,
                    &dsl::body(select, &mappings)?,
                )?;
                answered["hits"]["hits"]
                    .as_array()
                    .map(|hits| {
                        hits.iter()
                            .map(|hit| rows::row(&columns, &hit["_source"]))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            Ok((columns, rows))
        }
    }
}

/// The rows of a grouped `select`: its groups, pass by pass and page by page.
fn grouped_rows(
    engine: &Engine,
    reader: &Reader,
    select: &Select,
    columns: &[Column],
    mappings: &Mappings,
) -> Result<Vec<Vec<Value>>, SqlError> {
    let aggregates = grouped::aggregates(select);
    let mut groups = Vec::new();
    for missing in grouped::passes(select) {
        let mut after = None;
        loop {
            let body = grouped::body(select, &aggregates, mappings, &missing, after.as_ref())?;
            let answered = search(engine, reader, &select.index, &body)?;
            let (page, next) = grouped::page(select, &aggregates, &missing, &answered);
            groups.extend(page);
            match next {
                Some(key) => after = Some(key),
                None => break,
            }
        }
    }
    Ok(grouped::rows(
        select,
        columns,
        &aggregates,
        mappings,
        &groups,
    ))
}

/// The indices `expression` names, as `reader` may read them, each once with its mappings.
fn indices(
    engine: &Engine,
    reader: &Reader,
    expression: &str,
) -> Result<Vec<(String, Mappings)>, SqlError> {
    let (targets, _) =
        restrictions::targets(engine, reader, expression).map_err(|error| engine_error(&error))?;
    let mut indices: Vec<(String, Mappings)> = Vec::new();
    for (meta, _) in targets {
        if !indices.iter().any(|(name, _)| *name == meta.name) {
            indices.push((meta.name.clone(), meta.mappings.clone()));
        }
    }
    Ok(indices)
}

/// The `_search` answer of `body` on `index`, as `reader` may read it.
fn search(engine: &Engine, reader: &Reader, index: &str, body: &Value) -> Result<Value, SqlError> {
    let raw = body.to_string();
    let node = search::request::body(raw.as_bytes()).map_err(|error| engine_error(&error))?;
    let mut parsed =
        search::request::search(node.as_ref(), None, None).map_err(|error| engine_error(&error))?;
    let searched = Searched {
        index,
        reader,
        only: None,
    };
    answer(engine, &searched, &mut parsed, raw.as_bytes(), None)
        .map_err(|error| engine_error(&error))
}

/// An error of a search, as the SQL plugin wraps it.
fn engine_error(error: &IndexError) -> SqlError {
    let status = OpenSearchError::from(error.clone()).status().as_u16();
    SqlError::engine(error, status)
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
