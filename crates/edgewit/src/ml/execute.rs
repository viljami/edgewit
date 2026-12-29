//! `_plugins/_ml/_execute/{algorithm}` (ADR 0484): algorithms that keep nothing of what they are given. One finds the groups
//! of documents that a change of a metric comes from, with searches that are made with the rights of the caller.

use std::sync::Arc;

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::{IntoResponse as _, Response},
};
use edgewit_agents::fault::Fault;
use edgewit_core::sql::Failure;
use edgewit_learn::{
    calculate,
    localize::{Groups, Request, values},
};
use edgewit_ml::Refusal;
use edgewit_security::Subject;
use serde_json::{Value, json};

use super::{
    Params, checked, parse,
    train::{Failed, found},
};
use crate::{
    error::OpenSearchError, params, render, security::Caller, sm_jobs::encode, state::AppState,
};

impl From<Failed> for Fault {
    fn from(failed: Failed) -> Self {
        match failed {
            Failed::Own(error) => error.into(),
            Failed::Search(status, answer) => {
                let status = status.as_u16();
                let Failure { kind, reason, .. } = Failure::of(status, &answer);
                Self {
                    status,
                    kind,
                    reason,
                }
            }
        }
    }
}

/// Handles `POST /_plugins/_ml/_execute/{algorithm}`: runs an algorithm, and answers its result.
///
/// # Errors
///
/// 400 for a body that cannot be used, and what a search answers when it fails.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/_execute/{algorithm}",
    params(
        ("algorithm" = String, Path, description = "The algorithm: `anomaly_localization` or `local_sample_calculator`."),
        ("async" = Option<bool>, Query, description = "Taken and not followed, as in OpenSearch."),
    ),
    responses(
        (status = 200, description = "The result."),
        (status = 400, description = "It cannot be used."),
        (status = 404, description = "No such index.")
    )
)]
pub async fn execute(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["async"])?;
    params::boolean(&query, "async")?;
    let body = parse(&body, "request body is required")?;
    let unread = |fault| OpenSearchError::from(Refusal::from(fault));
    let done = match name.to_ascii_uppercase().as_str() {
        "LOCAL_SAMPLE_CALCULATOR" => {
            let request = calculate::Request::read(&body).map_err(unread)?;
            let done = request.run().map(|result| json!({ "result": result }));
            done.map_err(|fault| Refusal::from(fault).into())
        }
        "ANOMALY_LOCALIZATION" => {
            let request = Request::read(&body).map_err(unread)?;
            let caller = caller.map(|Extension(caller)| caller.0);
            Box::pin(localized(&state, caller.as_ref(), &request)).await
        }
        // It needs a model that only a machine learning library runs.
        "METRICS_CORRELATION" => {
            Err(Refusal::bad("This algorithm is not enabled from settings").into())
        }
        _ => return Err(OpenSearchError::from(Refusal::bad("Wrong function name")).into_response()),
    };
    done.map(|answer| render::json(&answer, pretty))
        .map_err(|fault| refused(&fault, pretty))
}

fn refused(fault: &Fault, pretty: bool) -> Response {
    let status = StatusCode::from_u16(fault.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, render::json(&fault.body(), pretty)).into_response()
}

/// How each metric of `request` changed from the first stretch of time to the later ones, and which groups changed most.
async fn localized(
    state: &AppState,
    caller: Option<&Arc<Subject>>,
    request: &Request,
) -> Result<Value, Fault> {
    let index = encode(&request.index);
    let stretches = request.stretches().map_err(Refusal::from)?;
    let mut results = Vec::with_capacity(request.metrics.len());
    for metric in &request.metrics {
        let name = metric.0.as_str();
        let answer = found(state, caller, &index, &request.overall(&stretches, metric)).await?;
        let overall = values(&answer["aggregations"], name).map_err(Refusal::from)?;
        let overall: Vec<f64> = overall.into_iter().map(|(_, value)| value).collect();
        let shown = stretches.iter().zip(&overall).map(|((start, end), value)| {
            json!({"start_time": start, "end_time": end, "overall_aggregate_value": value})
        });
        let mut shown: Vec<Value> = shown.collect();
        let changed = request.changed(&stretches, &overall);
        if !changed.is_empty() {
            // The first stretch, and those that differ from it.
            let looked: Vec<_> = std::iter::once(&0)
                .chain(&changed)
                .map(|at| stretches[*at])
                .collect();
            let now: Vec<f64> = changed.iter().map(|at| overall[*at]).collect();
            let mut groups = Groups::new(request, name, overall[0], &now);
            let mut after = None;
            loop {
                let search = request.grouped(&looked, metric, after.as_ref());
                let answer = found(state, caller, &index, &search).await?;
                after = groups.add(&answer).map_err(Refusal::from)?;
                if after.is_none() {
                    break;
                }
            }
            for (at, groups) in changed.into_iter().zip(groups.show()) {
                if !groups.is_empty() {
                    shown[at]["entities"] = groups.into();
                }
            }
        }
        results.push(json!({"name": name, "result": {"buckets": shown}}));
    }
    Ok(json!({ "results": results }))
}
