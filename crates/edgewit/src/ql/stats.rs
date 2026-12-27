//! `GET` and `POST /_plugins/_sql/stats` and `/_plugins/_ppl/stats`: how many statements the node that answers got
//! (ADR 0402). Both show the counts of both languages, as OpenSearch's plugin does.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/monitoring/>

use axum::{extract::Query, http::Uri, response::Response};
use serde_json::{Map, Value};

use super::counts::{PPL, SQL};
use crate::{params, render};

/// What OpenSearch's plugin counts of features that Edgewit does not have: queries on Spark, data sources, and cursors of
/// its old engine.
const NEVER: &str = "active_async_query_sessions_count active_async_query_statements_count \
                     async_query_cancel_api_failed_request_count_cuserr async_query_cancel_api_failed_request_count_syserr \
                     async_query_cancel_api_request_count async_query_create_api_failed_request_count_cuserr \
                     async_query_create_api_failed_request_count_syserr async_query_create_api_request_count \
                     async_query_get_api_failed_request_count_cuserr async_query_get_api_failed_request_count_syserr \
                     async_query_get_api_request_count circuit_breaker datasource_create_request_count \
                     datasource_delete_request_count datasource_failed_request_count_cuserr \
                     datasource_failed_request_count_syserr datasource_get_request_count datasource_patch_request_count \
                     datasource_put_request_count default_cursor_request_count default_cursor_request_total \
                     emr_batch_jobs_creation_count emr_cancel_job_request_failure_count emr_get_job_request_failure_count \
                     emr_interactive_jobs_creation_count emr_start_job_request_failure_count \
                     emr_streaming_jobs_creation_count failed_request_count_cb \
                     streaming_job_housekeeper_task_failure_count";

type Parameters = Query<Vec<(String, String)>>;

/// Handles `GET /_plugins/_sql/stats`.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_plugins/_sql/stats",
    responses((status = 200, description = "How many statements of SQL and PPL this node got."))
)]
pub async fn sql(uri: Uri, Query(query): Parameters) -> Result<Response, Response> {
    answer(&uri, &query)
}

/// Handles `POST /_plugins/_sql/stats`, as `GET`.
///
/// # Errors
///
/// As [`sql`].
#[utoipa::path(
    post,
    path = "/_plugins/_sql/stats",
    responses((status = 200, description = "How many statements of SQL and PPL this node got."))
)]
pub async fn post_sql(uri: Uri, Query(query): Parameters) -> Result<Response, Response> {
    answer(&uri, &query)
}

/// Handles `GET /_plugins/_ppl/stats`.
///
/// # Errors
///
/// As [`sql`].
#[utoipa::path(
    get,
    path = "/_plugins/_ppl/stats",
    responses((status = 200, description = "How many statements of SQL and PPL this node got."))
)]
pub async fn ppl(uri: Uri, Query(query): Parameters) -> Result<Response, Response> {
    answer(&uri, &query)
}

/// Handles `POST /_plugins/_ppl/stats`, as `GET`.
///
/// # Errors
///
/// As [`sql`].
#[utoipa::path(
    post,
    path = "/_plugins/_ppl/stats",
    responses((status = 200, description = "How many statements of SQL and PPL this node got."))
)]
pub async fn post_ppl(uri: Uri, Query(query): Parameters) -> Result<Response, Response> {
    answer(&uri, &query)
}

fn answer(uri: &Uri, query: &[(String, String)]) -> Result<Response, Response> {
    params::check(uri, query, &[])?;
    let pretty = render::is_pretty(query)?;
    let mut body: Map<String, Value> = NEVER
        .split(' ')
        .map(|name| (name.to_owned(), 0.into()))
        .collect();
    for (prefix, counts) in [("", &SQL), ("ppl_", &PPL)] {
        for (name, count) in counts.shown() {
            body.insert(format!("{prefix}{name}"), count.into());
        }
    }
    Ok(render::json(&body.into(), pretty))
}
