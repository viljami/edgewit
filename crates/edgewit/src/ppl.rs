//! `POST /_plugins/_ppl` (ADR 0048): a PPL query, run as searches and then on the rows, answered as OpenSearch's
//! SQL plugin answers PPL, in `jdbc` (the default), `csv` or `raw`.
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
    ppl::{
        self,
        parser::{self, Query as PplQuery},
        plan,
        table::Table,
    },
    sql::{
        SqlError,
        format::{self, Format},
        rows::Column,
    },
};
use serde_json::{Value, json};

use crate::{
    error::OpenSearchError,
    params,
    ql::{self, Runner},
    search::searching,
    security::{Caller, restrictions::Reader},
    sql::{refused, text},
    state::AppState,
};

const PARAMS: &[&str] = &["format", "sanitize"];

/// Handles `POST /_plugins/_ppl`.
///
/// # Errors
///
/// The plugin's errors: 400 for a query that does not parse or names unknown fields, 404 for a missing index.
#[utoipa::path(
    post,
    path = "/_plugins/_ppl",
    responses((status = 200, description = "The query's columns and rows."))
)]
pub async fn post(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    params::check(&uri, &query, PARAMS)?;
    let sanitize = params::boolean(&query, "sanitize")?.unwrap_or(true);
    // The PPL endpoint answers these two as OpenSearch errors, not in the plugin's own shape.
    let format = Format::named(params::last(&query, "format"))
        .map_err(|error| OpenSearchError::illegal_argument(error.details).into_response())?;
    let (text_query, fetch) = statement(&body).ok_or_else(payload)?;
    if state.cluster.is_some() {
        return Err(refused(&ppl::unsupported("PPL in a cluster")));
    }
    let parsed = parser::parse(&text_query).map_err(|error| refused(&error))?;
    let engine = state.engine;
    let (columns, mut rows) = searching(move || Ok(execute(&engine, &reader, &parsed)))
        .await?
        .map_err(|error| refused(&error))?;
    // PPL reads `fetch_size` as the most rows to answer, without a cursor.
    if let Some(fetch) = fetch.filter(|fetch| *fetch > 0) {
        rows.truncate(usize::try_from(fetch).unwrap_or(usize::MAX));
    }
    Ok(match format {
        Format::Jdbc => {
            let answer = ppl::jdbc(&columns, &rows);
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

/// The query of the body and its `fetch_size`: `{"query": "...", "fetch_size": n}`.
fn statement(body: &[u8]) -> Option<(String, Option<u64>)> {
    let parsed: Value = serde_json::from_slice(body).ok()?;
    let query = parsed.get("query").and_then(Value::as_str)?.to_owned();
    Some((query, parsed.get("fetch_size").and_then(Value::as_u64)))
}

/// The answer to a body without a query, as the plugin's JSON library fails on it.
fn payload() -> Response {
    let reason = "Failed to parse request payload";
    let body = json!({
        "error": {
            "root_cause": [{"type": "illegal_argument_exception", "reason": reason}],
            "type": "illegal_argument_exception",
            "reason": reason,
            "caused_by": {"type": "j_s_o_n_exception", "reason": "JSONObject[\"query\"] not found."},
        },
        "status": 400,
    });
    (
        StatusCode::BAD_REQUEST,
        [(CONTENT_TYPE, "application/json; charset=UTF-8")],
        format!("{body:#}"),
    )
        .into_response()
}

/// Runs `query` as `reader` may: its search, then the rest of its commands on the rows.
fn execute(
    engine: &Engine,
    reader: &Reader,
    query: &PplQuery,
) -> Result<(Vec<Column>, Vec<Vec<Value>>), SqlError> {
    let runner = Runner {
        engine,
        reader,
        wrap: ppl::engine,
    };
    let planned = plan::plan(query);
    let mappings = ql::merged(&runner.indices(&planned.select.index)?);
    let columns = plan::columns(&planned.select, &mappings)?;
    let table = if planned.select.is_grouped() {
        let rows = runner.grouped(&planned.select, &columns, &mappings)?;
        Table::of_groups(columns, rows)
    } else {
        Table::of_sources(&mappings, &runner.sources(&planned.select, &mappings)?)
            .sorted(!planned.select.order.is_empty())
    };
    let table = table.apply(&planned.rest)?;
    let rows = table.rows();
    Ok((table.columns, rows))
}
