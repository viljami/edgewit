//! The API of the alerts, and what the job says about itself.

use std::{collections::HashMap, sync::PoisonError};

use axum::{
    Extension, Router,
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_alerting::{Refusal, alert::Alert, find};
use serde_json::{Map, Value, json};

use super::{
    Params,
    kept::{self, OF_MONITORS, Shelf},
    monitors::MONITOR,
    parse, store,
    teams::Team,
};
use crate::{
    error::OpenSearchError,
    indices::blocking,
    internal::Failed,
    params, render,
    security::{Caller, audit::now_millis},
    state::AppState,
};

const PARAMS: &[&str] = &[
    "monitorId",
    "alertState",
    "severityLevel",
    "searchString",
    "size",
    "startIndex",
    "sortString",
    "sortOrder",
    "missing",
];

/// Handles `GET /_plugins/_alerting/monitors/alerts`: the alerts that the parameters ask for, open ones and those that
/// are over.
///
/// # Errors
///
/// 400 for a parameter that cannot be used.
#[utoipa::path(
    get,
    path = "/_plugins/_alerting/monitors/alerts",
    params(
        ("monitorId" = Option<String>, Query, description = "Only of this monitor."),
        ("alertState" = Option<String>, Query, description = "`ACTIVE`, `ACKNOWLEDGED`, `ERROR`, `COMPLETED`, `DELETED` or `ALL`."),
        ("severityLevel" = Option<String>, Query, description = "`1` to `5`, or `ALL`."),
        ("searchString" = Option<String>, Query, description = "Words in the names of the monitor and the trigger."),
        ("sortString" = Option<String>, Query, description = "The field to sort by."),
        ("sortOrder" = Option<String>, Query, description = "`asc` or `desc`."),
        ("size" = Option<usize>, Query, description = "How many, 20 by default."),
        ("startIndex" = Option<usize>, Query, description = "The first.")
    ),
    responses((status = 200, description = "`alerts` and `totalAlerts`."))
)]
pub async fn list(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let mut body = find::alerts(&query).map_err(OpenSearchError::from)?;
    let team = Team::of(&state, caller.as_ref());
    team.narrow(&store::read(&state).await?, &mut body);
    let api = state.node.alerting.api()?;
    let (alerts, total) = found(&api, &OF_MONITORS, &body).await?;
    let answer = json!({"alerts": alerts, "totalAlerts": total});
    Ok(render::json(&answer, pretty))
}

/// The alerts that the search `body` finds, as the API shows them, and how many there are.
pub(crate) async fn found(
    api: &Router,
    shelf: &Shelf,
    body: &Value,
) -> Result<(Vec<Value>, u64), OpenSearchError> {
    let found = kept::find(api, shelf, body).await.map_err(refused)?;
    let hits = found["hits"]["hits"].as_array().into_iter().flatten();
    let alerts = hits.map(|hit| {
        let mut alert = hit["_source"].clone();
        alert["version"] = hit["_version"].clone();
        alert
    });
    let total = found["hits"]["total"]["value"].as_u64().unwrap_or(0);
    Ok((alerts.collect(), total))
}

/// Handles `POST /_plugins/_alerting/monitors/{id}/_acknowledge/alerts`: somebody takes care of the alerts, so nothing
/// more is sent about them until they are over.
///
/// # Errors
///
/// 400 without an alert, 500 without the monitor, as in OpenSearch.
#[utoipa::path(
    post,
    path = "/_plugins/_alerting/monitors/{id}/_acknowledge/alerts",
    params(("id" = String, Path, description = "The monitor.")),
    responses(
        (status = 200, description = "The ids of the alerts under `success` and `failed`."),
        (status = 400, description = "No alert is named."),
        (status = 500, description = "No such monitor.")
    )
)]
pub async fn acknowledge(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["refresh"])?;
    let pretty = render::is_pretty(&query)?;
    let named = named(&body)?;
    let team = Team::of(&state, caller.as_ref());
    team.check().map_err(OpenSearchError::from)?;
    let monitors = store::read(&state).await?;
    let stored = monitors.monitors.get(&id);
    let stored = stored.ok_or_else(|| no_such(MONITOR, &id))?;
    if !team.may_use(stored) {
        let reason = "Not allowed to acknowledge alerts for this monitor";
        return Err(OpenSearchError::from(Refusal::status(403, reason)).into());
    }
    let answer = take_care(&state, &OF_MONITORS, &id, ("monitor_id", &named))
        .await?
        .1;
    Ok(render::json(&answer, pretty))
}

/// That the monitor or workflow `id` is not there, as whoever acknowledges its alerts is told.
pub(super) fn no_such(what: &str, id: &str) -> OpenSearchError {
    let refusal = Refusal {
        status: 500,
        cause: "org.opensearch.ResourceNotFoundException",
        reason: format!("No {what} found with id [{id}]"),
    };
    refusal.into()
}

/// The ids of the alerts in `body`, each once.
pub(crate) fn named(body: &[u8]) -> Result<Vec<String>, OpenSearchError> {
    let body = parse(body)?;
    let named = body["alerts"].as_array().into_iter().flatten();
    let named = named.filter_map(Value::as_str).map(str::to_owned);
    let mut named: Vec<String> = named.collect();
    named.sort_unstable();
    named.dedup();
    if named.is_empty() {
        let reason = "You must provide at least one alert id.";
        return Err(OpenSearchError::illegal_argument(reason));
    }
    Ok(named)
}

/// Acknowledges the alerts in `shelf` that are `named`, whose `field` is `id`. Answers those that are there as they were
/// before, and which were acknowledged.
pub(crate) async fn take_care(
    state: &AppState,
    shelf: &'static Shelf,
    id: &str,
    (field, named): (&str, &[String]),
) -> Result<(Vec<Alert>, Value), OpenSearchError> {
    let named: Vec<&str> = named.iter().map(String::as_str).collect();
    let api = state.node.alerting.api()?;
    let busy = state.node.alerting.busy(id);
    let _busy = busy.lock().await;
    let before = kept::named(&api, shelf, id, (field, &named))
        .await
        .map_err(refused)?;
    let now = now_millis();
    let (after, answer) = acknowledged(&before, &named, now);
    let saved = kept::save(&api, &state.engine, shelf, (&before, &after), now).await;
    saved.map_err(refused)?;
    Ok((before, answer))
}

/// `alerts` after somebody acknowledged those `named`, and the answer that says which were.
fn acknowledged(alerts: &[Alert], named: &[&str], now: i64) -> (Vec<Alert>, Value) {
    let mut after = alerts.to_vec();
    let at: HashMap<&str, usize> = alerts
        .iter()
        .map(|alert| alert.id.as_str())
        .zip(0..)
        .collect();
    let mut success = Vec::new();
    let mut failed = Vec::new();
    for id in named {
        let done = match at.get(id) {
            Some(at) => after[*at].acknowledge(now).map_err(str::to_owned),
            None => Err(format!(
                "Alert: {id} does not exist (it may have already completed)."
            )),
        };
        match done {
            Ok(()) => success.push(*id),
            Err(reason) => failed.push(json!({*id: {"failed_reason": reason}})),
        }
    }
    (after, json!({"success": success, "failed": failed}))
}

/// Handles `GET /_plugins/_alerting/stats`: when the node that runs the monitors last ran each.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_plugins/_alerting/stats",
    responses((status = 200, description = "The node that runs the monitors, with `jobs_info`."))
)]
pub async fn stats(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let node = std::sync::Arc::clone(&state.node);
    let stored = blocking(move || Ok(store::load(&node.data_dir)?)).await?;
    let node = &state.node;
    let jobs: Map<String, Value> = {
        let ran = node.alerting.ran.lock();
        let ran = ran.unwrap_or_else(PoisonError::into_inner);
        let shown = ran.iter().map(|(id, at)| {
            (
                id.clone(),
                json!({"last_execution_time": at, "running_on_time": true}),
            )
        });
        shown.collect()
    };
    let answer = json!({
        "_nodes": {"total": 1, "successful": 1, "failed": 0},
        "cluster_name": node.cluster_name,
        "plugins.scheduled_jobs.enabled": true,
        "scheduled_job_index_exists": stored.next > 0,
        "nodes_on_schedule": 1,
        "nodes_not_on_schedule": 0,
        "nodes": {&node.id: {
            "name": node.name,
            "schedule_status": "green",
            "roles": node.sorted_roles(),
            "jobs_info": jobs,
        }},
    });
    Ok(render::json(&answer, pretty))
}

fn refused(failed: Failed) -> OpenSearchError {
    Refusal::status(failed.status, failed.reason).into()
}

#[cfg(test)]
mod tests;
