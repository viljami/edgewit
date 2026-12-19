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
    sql::{
        SqlError, catalog,
        format::{self, Format},
        parser::{self, Statement},
        rows::{self, Column},
    },
};
use serde_json::Value;

use crate::{
    indices::blocking,
    params,
    ql::{self, Runner},
    security::{Caller, restrictions::Reader},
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
    let runner = Runner {
        engine,
        reader,
        wrap: SqlError::engine,
    };
    let indices = runner.indices(&statement.index())?;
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
            let mappings = ql::merged(&indices);
            let columns = rows::columns(select, &mappings)?;
            let rows = if select.is_grouped() {
                runner.grouped(select, &columns, &mappings)?
            } else {
                runner
                    .sources(select, &mappings)?
                    .iter()
                    .map(|source| rows::row(&columns, source))
                    .collect()
            };
            Ok((columns, rows))
        }
    }
}

pub(crate) fn text(body: String) -> Response {
    ([(CONTENT_TYPE, "text/plain; charset=UTF-8")], body).into_response()
}

/// An error as the SQL plugin answers it.
pub(crate) fn refused(error: &SqlError) -> Response {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::BAD_REQUEST);
    (
        status,
        [(CONTENT_TYPE, "application/json; charset=UTF-8")],
        format!("{:#}", error.render()),
    )
        .into_response()
}
