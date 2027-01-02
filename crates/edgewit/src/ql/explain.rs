//! `POST /_plugins/_sql/_explain` and `/_plugins/_ppl/_explain`: what a statement would search and do with the hits, without
//! doing it (ADR 0402).
//! <https://docs.opensearch.org/3.10/search-plugins/sql/sql-ppl-api/#explain-api>

use axum::{
    Extension,
    body::Bytes,
    extract::{FromRef, Query, State},
    http::Uri,
    response::{IntoResponse, Response},
};
use edgewit_core::{
    ppl::{self, plan},
    sql::{
        SqlError,
        explain::{self, Step},
        format::Format,
        parser::{self, Statement},
    },
};

use super::{
    Runner,
    counts::{PPL, SQL},
    merged,
    settings::{PPL_ENABLED, SQL_ENABLED, check},
};
use crate::{
    error::OpenSearchError,
    params,
    search::scroll::Holders,
    security::{Caller, restrictions::Reader},
    sql::{self, Request, json_response, refused},
    state::AppState,
};

type Parameters = Query<Vec<(String, String)>>;

/// Handles `POST /_plugins/_sql/_explain`.
///
/// # Errors
///
/// Those of running the statement, but for its values, and a 400 for a `JOIN`, a subquery, `SHOW` and `DESCRIBE`.
#[utoipa::path(
    post,
    path = "/_plugins/_sql/_explain",
    responses((status = 200, description = "`root`: the operators that answer the statement."))
)]
pub async fn sql(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Parameters,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    SQL.count(of_sql(&state, &reader, (&uri, &query), &body))
}

fn of_sql(
    state: &AppState,
    reader: &Reader,
    (uri, query): (&Uri, &[(String, String)]),
    body: &[u8],
) -> Result<Response, Response> {
    params::check(uri, query, sql::PARAMS)?;
    let steps = || {
        check(&state.node, SQL_ENABLED)?;
        Format::named(params::last(query, "format"))?;
        let text = match sql::request(body)? {
            Request::Query { text, fetch: 0 } => text,
            Request::Query { .. } => {
                return Err(unexplained(
                    "NotImplementedException",
                    "`explain` feature for paginated requests is not implemented yet.",
                ));
            }
            Request::Cursor(_) => {
                return Err(unexplained(
                    "UnsupportedOperationException",
                    "Explain of a paged query continuation is not supported. Use `explain` for the initial query \
                     request.",
                ));
            }
        };
        let Statement::Select(select) = parser::parse(&text)? else {
            return Err(SqlError::unsupported(
                "The explanation of SHOW and DESCRIBE",
            ));
        };
        let indices = if select.reads() && select.tables.is_empty() {
            runner(state, reader, SqlError::engine).indices(&select.index)?
        } else {
            Vec::new()
        };
        explain::select(&select, &merged(&indices))
    };
    answer(steps())
}

/// Handles `POST /_plugins/_ppl/_explain`.
///
/// # Errors
///
/// Those of running the query, but for its values, and a 400 for a `mode` or a `format` that shows OpenSearch's planner.
#[utoipa::path(
    post,
    path = "/_plugins/_ppl/_explain",
    responses((status = 200, description = "`root`: the operators that answer the query."))
)]
pub async fn ppl(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Parameters,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    PPL.count(Box::pin(of_ppl(&state, &reader, (&uri, &query), &body)).await)
}

/// The parameters of PPL's `_explain`; those that shape rows change nothing here, as in OpenSearch.
const PARAMS: &[&str] = &[
    "format",
    "mode",
    "sanitize",
    "fetch_size",
    "include_metadata",
];

async fn of_ppl(
    state: &AppState,
    reader: &Reader,
    (uri, query): (&Uri, &[(String, String)]),
    body: &[u8],
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    let named = |name| {
        params::last(query, name)
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    let format = named("format");
    if !["", "json", "yaml", "simple", "standard", "extended", "cost"].contains(&format.as_str()) {
        let why = format!("Failed to create executor due to unknown response format: {format}");
        return Err(OpenSearchError::illegal_argument(why).into_response());
    }
    let (text, _) = crate::ppl::statement(body).ok_or_else(crate::ppl::payload)?;
    if format == "yaml" {
        return Err(refused(&ppl::unsupported("The format [yaml]")));
    }
    let (written, text) = ppl::parser::explained(&text).unwrap_or((String::new(), &text));
    of_query(state, reader, &[format, named("mode"), written], text).await
}

/// The operators that answer the PPL query `text`, shown in the standard form alone.
pub(crate) async fn of_query(
    state: &AppState,
    reader: &Reader,
    modes: &[String],
    text: &str,
) -> Result<Response, Response> {
    let steps = async {
        check(&state.node, PPL_ENABLED)?;
        for mode in modes {
            if ["simple", "extended", "cost"].contains(&mode.as_str()) {
                return Err(ppl::unsupported(&format!("The explain mode [{mode}]")));
            }
        }
        let parsed = ppl::parser::parse(text)?;
        if parsed.indices() != [parsed.index.as_str()] {
            let what = "Explaining a query that is not one search";
            return Err(ppl::unsupported(what));
        }
        let runner = runner(state, reader, ppl::engine);
        if let Some(metric) = runner.metric(&parsed.index)? {
            return runner.explained(parsed, &metric).await;
        }
        let mappings = merged(&runner.indices(&parsed.index)?);
        let planned = plan::plan(&plan::unqualified(parsed, &mappings))?;
        plan::check(&planned.select, &mappings)?;
        ppl::explain::steps(&planned, &mappings)
    };
    answer(steps.await)
}

fn runner<'a>(
    state: &'a AppState,
    reader: &'a Reader,
    wrap: fn(&edgewit_core::sql::Failure) -> SqlError,
) -> Runner<'a> {
    Runner {
        engine: &state.engine,
        cluster: state.cluster.as_ref(),
        reader,
        wrap,
        held: Holders::from_ref(state),
        owner: None,
        cluster_name: &state.node.cluster_name,
    }
}

fn answer(steps: Result<Vec<Step>, SqlError>) -> Result<Response, Response> {
    steps
        .map(|steps| json_response(&explain::render(steps)))
        .map_err(|error| refused(&error))
}

/// OpenSearch's 500 for a request with pages.
fn unexplained(kind: &str, details: &str) -> SqlError {
    SqlError {
        status: 500,
        kind: kind.to_owned(),
        reason: "There was internal problem at backend".to_owned(),
        details: details.to_owned(),
    }
}
