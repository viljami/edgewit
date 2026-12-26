//! What the detectors said: searches over their results, the entities with the worst of them, and deleting some.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_detector::{
    result::ALIAS,
    top::{Top, Which},
};
use serde_json::{Value, json};

use super::{Params, Who, access::Access, checked, parse, store, user};
use crate::{
    error::OpenSearchError, internal, node::Node, params, render, sm_jobs::encode, state::AppState,
};

/// Handles `GET /_plugins/_anomaly_detection/detectors/results/_search`: searches the results.
///
/// # Errors
///
/// Those of a search.
#[utoipa::path(
    get,
    path = "/_plugins/_anomaly_detection/detectors/results/_search",
    responses((status = 200, description = "The results that match."))
)]
pub async fn search(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let access = Access::of(&state.engine, &state.node, None).map_err(OpenSearchError::from)?;
    let answer = access.results(&with_numbers(&state.node, &body)?).await;
    Ok(render::json(
        &answer.map_err(OpenSearchError::from)?,
        pretty,
    ))
}

/// Handles `POST /_plugins/_anomaly_detection/detectors/results/_search`: the search of `GET`.
///
/// # Errors
///
/// Those of a search.
#[utoipa::path(
    post,
    path = "/_plugins/_anomaly_detection/detectors/results/_search",
    responses((status = 200, description = "The results that match."))
)]
pub async fn search_post(
    state: State<AppState>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    search(state, uri, query, body).await
}

/// Handles `GET /_plugins/_anomaly_detection/detectors/results/_search/{index}`: searches also the results in an index
/// that detectors name, or with `only_query_custom_result_index=true` only those.
///
/// # Errors
///
/// Those of a search, and 403 when the user may not search the index.
#[utoipa::path(
    get,
    path = "/_plugins/_anomaly_detection/detectors/results/_search/{index}",
    params(
        ("index" = String, Path, description = "The `result_index` of a detector."),
        ("only_query_custom_result_index" = Option<bool>, Query, description = "Whether to search only this one.")
    ),
    responses((status = 200, description = "The results that match."))
)]
pub async fn search_own(
    State(state): State<AppState>,
    caller: Who,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    const ONLY: &str = "only_query_custom_result_index";
    let pretty = checked(&uri, &query, &[ONLY])?;
    let only = params::boolean(&query, ONLY)? == Some(true);
    let user = user(&state.node, caller)?;
    let access = Access::of(&state.engine, &state.node, user).map_err(OpenSearchError::from)?;
    let index = if only {
        index
    } else {
        format!("{ALIAS}*,{index}")
    };
    let path = format!(
        "/{}/_search",
        index.split(',').map(encode).collect::<Vec<_>>().join(",")
    );
    let answer = access
        .ask(
            Method::POST,
            &path,
            Some(&with_numbers(&state.node, &body)?),
        )
        .await;
    Ok(render::json(
        &answer.map_err(OpenSearchError::from)?,
        pretty,
    ))
}

/// Handles `POST /_plugins/_anomaly_detection/detectors/results/_search/{index}`: the search of `GET`.
///
/// # Errors
///
/// Those of `GET`.
#[utoipa::path(
    post,
    path = "/_plugins/_anomaly_detection/detectors/results/_search/{index}",
    params(
        ("index" = String, Path, description = "The `result_index` of a detector."),
        ("only_query_custom_result_index" = Option<bool>, Query, description = "Whether to search only this one.")
    ),
    responses((status = 200, description = "The results that match."))
)]
pub async fn search_own_post(
    state: State<AppState>,
    caller: Who,
    index: Path<String>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    search_own(state, caller, index, uri, query, body).await
}

/// The search `body`, whose hits show their versions as OpenSearch has it here.
fn with_numbers(node: &Node, body: &[u8]) -> Result<Value, OpenSearchError> {
    let mut body = parse(body)?;
    internal::check_reach(node, &body)?;
    body["version"] = json!(true);
    body["seq_no_primary_term"] = json!(true);
    Ok(body)
}

/// Handles `DELETE /_plugins/_anomaly_detection/detectors/results`: deletes the results that the `query` in the body
/// finds.
///
/// # Errors
///
/// 400 without a query.
#[utoipa::path(
    delete,
    path = "/_plugins/_anomaly_detection/detectors/results",
    responses(
        (status = 200, description = "How many were deleted, as `_delete_by_query` says it."),
        (status = 400, description = "There is no `query`.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let body = parse(&body)?;
    internal::check_reach(&state.node, &body)?;
    if body["query"].is_null() {
        return Err(OpenSearchError::illegal_argument("query is missing").into());
    }
    let access = Access::of(&state.engine, &state.node, None).map_err(OpenSearchError::from)?;
    let path = format!("/{ALIAS}*/_delete_by_query?refresh=true&expand_wildcards=open,hidden");
    let answer = access
        .own(Method::POST, &path, Some(&json!({"query": body["query"]})))
        .await;
    Ok(render::json(
        &answer.map_err(OpenSearchError::from)?,
        pretty,
    ))
}

/// Handles `GET /_plugins/_anomaly_detection/detectors/{id}/results/_topAnomalies`: the entities with the worst or the
/// most anomalies between `start_time_ms` and `end_time_ms`.
///
/// # Errors
///
/// 400 for a detector without categories, or a body that cannot be used, and 404 without the id.
#[utoipa::path(
    get,
    path = "/_plugins/_anomaly_detection/detectors/{id}/results/_topAnomalies",
    params(
        ("id" = String, Path, description = "The detector."),
        ("historical" = Option<bool>, Query, description = "Whether to look at the results of its last look at old documents.")
    ),
    responses(
        (status = 200, description = "The `buckets`, one for each entity."),
        (status = 404, description = "No such detector.")
    )
)]
pub async fn top(
    State(state): State<AppState>,
    caller: Who,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["historical"])?;
    let historical = params::boolean(&query, "historical")? == Some(true);
    let body = parse(&body)?;
    let stored = store::read(&state.node).await?;
    let entry = stored.get(&id).map_err(OpenSearchError::from)?;
    let detector = entry.definition().map_err(OpenSearchError::from)?;
    let which = if historical {
        Which::Old(entry.past.as_ref().map(|task| task.id.as_str()))
    } else {
        Which::New
    };
    let top = Top::parse(&body, (&id, &detector), which);
    let top = top.map_err(OpenSearchError::from)?;
    let search = top.search();
    let own = &detector.result_index;
    let user = if own.is_some() {
        user(&state.node, caller)?
    } else {
        None
    };
    let access = Access::of(&state.engine, &state.node, user).map_err(OpenSearchError::from)?;
    let answer = match own {
        Some(index) => {
            let path = format!("/{}/_search", encode(index));
            access.ask(Method::POST, &path, Some(&search)).await
        }
        None => access.results(&search).await,
    };
    let answer = top.buckets(&answer.map_err(OpenSearchError::from)?);
    Ok(render::json(&json!({"buckets": answer}), pretty))
}

/// Handles `POST /_plugins/_anomaly_detection/detectors/{id}/results/_topAnomalies`: that of `GET`.
///
/// # Errors
///
/// Those of `GET`.
#[utoipa::path(
    post,
    path = "/_plugins/_anomaly_detection/detectors/{id}/results/_topAnomalies",
    params(
        ("id" = String, Path, description = "The detector."),
        ("historical" = Option<bool>, Query, description = "Whether to look at the results of its last look at old documents.")
    ),
    responses(
        (status = 200, description = "The `buckets`, one for each entity."),
        (status = 404, description = "No such detector.")
    )
)]
pub async fn top_post(
    state: State<AppState>,
    caller: Who,
    id: Path<String>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    top(state, caller, id, uri, query, body).await
}
