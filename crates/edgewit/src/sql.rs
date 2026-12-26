//! `GET|POST /_plugins/_sql` (ADR 0046, ADR 0047): a `SELECT`, run as searches, or `SHOW TABLES` and `DESCRIBE`,
//! answered as OpenSearch's SQL plugin answers them, in `jdbc` (the default), `csv` or `raw`; with `fetch_size`, in
//! pages behind a cursor (ADR 0049).
//! <https://docs.opensearch.org/3.10/search-plugins/sql/sql-ppl-api/>

use axum::{
    Extension,
    body::Bytes,
    extract::{FromRef, Query, State},
    http::{StatusCode, Uri, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use edgewit_core::sql::{
    SqlError, catalog,
    expression::{Context, Dialect},
    format::{self, Format},
    grouped::Grouping,
    memory,
    parser::{self, Statement},
    rows::{self, Column},
};
use serde_json::{Value, json};

use crate::{
    params,
    ql::{self, Runner},
    search::scroll::Holders,
    security::{Caller, restrictions::Reader, user_name},
    state::AppState,
};

mod cursor;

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
    let owner = user_name(caller.as_deref());
    run(state, (reader, owner), &uri, &query, &body).await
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
    let owner = user_name(caller.as_deref());
    run(state, (reader, owner), &uri, &query, &body).await
}

async fn run(
    state: AppState,
    (reader, owner): (Reader, Option<String>),
    uri: &Uri,
    query: &[(String, String)],
    body: &[u8],
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    let sanitize = params::boolean(query, "sanitize")?.unwrap_or(true);
    let format = Format::named(params::last(query, "format")).map_err(|error| refused(&error))?;
    let request = request(body).map_err(|error| refused(&error))?;
    let runner = Runner {
        engine: &state.engine,
        cluster: state.cluster.as_ref(),
        reader: &reader,
        wrap: SqlError::engine,
        held: Holders::from_ref(&state),
        owner,
    };
    let answered = match request {
        Request::Cursor(text) => cursor::next(&runner, &text).await.map(Answer::Page),
        Request::Query { text, fetch } => match parser::parse(&text) {
            Err(error) => Err(error),
            // Pages need a scroll, which reads from the first hit: with an `OFFSET`, all rows come at once.
            Ok(Statement::Select(select))
                if fetch > 0
                    && format == Format::Jdbc
                    && !select.is_grouped()
                    && select.reads()
                    && select.offset == 0 =>
            {
                cursor::first(&runner, &select, (&text, fetch))
                    .await
                    .map(Answer::Page)
            }
            Ok(mut statement) => {
                // `csv` and `raw` answer only the first page.
                if let Statement::Select(select) = &mut statement
                    && fetch > 0
                    && !select.is_grouped()
                {
                    select.limit = Some(select.limit.map_or(fetch, |limit| limit.min(fetch)));
                }
                execute(&runner, &statement, &state.node.cluster_name)
                    .await
                    .map(|(columns, rows)| Answer::Table(columns, rows))
            }
        },
    }
    .map_err(|error| refused(&error))?;
    // What the answer keeps until it is written counts as the hits of a search do.
    let _held = match &answered {
        Answer::Page(_) => None,
        Answer::Table(_, rows) => Some(
            memory::hold(memory::size_sent(rows), "sql", Dialect::Sql)
                .map_err(|error| refused(&error))?,
        ),
    };
    Ok(match (answered, format) {
        (Answer::Page(answer), _) => json_response(&answer),
        (Answer::Table(columns, rows), Format::Jdbc) => {
            json_response(&format::jdbc(&columns, rows))
        }
        (Answer::Table(columns, rows), Format::Csv) => text(format::csv(&columns, &rows, sanitize)),
        (Answer::Table(columns, rows), Format::Raw) => text(format::raw(&columns, &rows)),
    })
}

/// A statement's columns and rows, or a page of a cursor, answered as it is.
enum Answer {
    Table(Vec<Column>, Vec<Vec<Value>>),
    Page(Value),
}

/// Handles `POST /_plugins/_sql/close`: frees a cursor's scroll.
///
/// # Errors
///
/// 400 for a body without a cursor, 500 for a cursor that does not read.
#[utoipa::path(
    post,
    path = "/_plugins/_sql/close",
    responses((status = 200, description = "`succeeded`."))
)]
pub async fn close(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let Ok(Request::Cursor(text)) = request(&body) else {
        return Err(refused(&SqlError::illegal_argument(
            "Failed to parse request payload",
        )));
    };
    let owner = user_name(caller.as_deref());
    let answer = cursor::close(&Holders::from_ref(&state), owner.as_deref(), &text)
        .await
        .map_err(|error| refused(&error))?;
    Ok(json_response(&answer))
}

fn json_response(answer: &Value) -> Response {
    (
        [(CONTENT_TYPE, "application/json; charset=UTF-8")],
        format!("{answer:#}"),
    )
        .into_response()
}

/// What the body asks: a statement and its page size, or the next page of a cursor.
enum Request {
    Query { text: String, fetch: u64 },
    Cursor(String),
}

/// The request of the body: `{"query": "...", "fetch_size": n}` or `{"cursor": "..."}`.
fn request(body: &[u8]) -> Result<Request, SqlError> {
    let payload = || SqlError::illegal_argument("Failed to parse request payload");
    let parsed: Value = serde_json::from_slice(body).map_err(|_| payload())?;
    if let Some(text) = parsed.get("query").and_then(Value::as_str) {
        let fetch = match parsed.get("fetch_size") {
            None | Some(Value::Null) => 0,
            Some(size) => size.as_u64().ok_or_else(|| {
                SqlError::illegal_argument("Fetch_size must be greater or equal to 0")
            })?,
        };
        return Ok(Request::Query {
            text: text.to_owned(),
            fetch,
        });
    }
    parsed
        .get("cursor")
        .and_then(Value::as_str)
        .map(|text| Request::Cursor(text.to_owned()))
        .ok_or_else(payload)
}

/// Runs `statement`: a `SELECT` as searches on its index, `SHOW` and `DESCRIBE` from the catalog of the cluster
/// `cluster`.
async fn execute(
    runner: &Runner<'_>,
    statement: &Statement,
    cluster: &str,
) -> Result<(Vec<Column>, Vec<Vec<Value>>), SqlError> {
    let indices = match statement {
        Statement::Select(select) if !select.reads() => Vec::new(),
        _ => runner.indices(&statement.index())?,
    };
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
            let context = Context::new(Dialect::Sql);
            if select.is_grouped() {
                let grouping = Grouping::of_index(select, &mappings, Dialect::Sql)?;
                let columns = grouping.columns.clone();
                let rows = runner
                    .grouped(select, grouping, (&mappings, context))
                    .await?;
                return Ok((columns, rows));
            }
            let columns = rows::columns(select, &mappings)?;
            let sources = if select.reads() {
                runner.sources(select, &mappings, &context).await?
            } else {
                vec![json!({})]
            };
            let rows = sources
                .iter()
                .map(|source| rows::row(&columns, source, &context))
                .collect::<Result<_, _>>()?;
            Ok((columns, rows))
        }
    }
}

/// The answer to closing a cursor.
pub(crate) fn closed() -> Response {
    json_response(&json!({"succeeded": true}))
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
