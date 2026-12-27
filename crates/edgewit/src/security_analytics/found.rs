//! The API of what detectors found: `_plugins/_security_analytics/findings` and `alerts`.

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::error::IndexError;
use edgewit_siem::find::{self, Whose};
use serde_json::{Value, json};

use super::{Params, checked};
use crate::{
    alerting::{
        alerts::{found, take_care},
        findings,
        kept::OF_DETECTORS,
        parse,
        store::{self, Monitors},
    },
    error::OpenSearchError,
    render,
    security::{Caller, audit::now_millis},
    state::AppState,
};

const ALERT_PARAMS: &[&str] = &[
    "detector_id",
    "detectorType",
    "severityLevel",
    "severityLevels",
    "alertState",
    "alertStates",
    "startTime",
    "endTime",
    "searchString",
    "size",
    "startIndex",
    "sortString",
    "sortOrder",
    "missing",
];

const FINDING_PARAMS: &[&str] = &[
    "detector_id",
    "detectorType",
    "findingIds",
    "severity",
    "detectionType",
    "startTime",
    "endTime",
    "searchString",
    "size",
    "startIndex",
    "sortString",
    "sortOrder",
    "missing",
];

/// Handles `GET /_plugins/_security_analytics/alerts`: the alerts of detectors, open ones and those that are over.
///
/// # Errors
///
/// 400 for a parameter that cannot be used, 404 without such a detector.
#[utoipa::path(
    get,
    path = "/_plugins/_security_analytics/alerts",
    params(
        ("detector_id" = Option<String>, Query, description = "Only of this detector."),
        ("detectorType" = Option<String>, Query, description = "Only of detectors for this type of logs, such as `linux`."),
        ("alertState" = Option<String>, Query, description = "`ACTIVE`, `ACKNOWLEDGED`, `ERROR`, `COMPLETED`, `DELETED` or `ALL`."),
        ("alertStates" = Option<String>, Query, description = "Several of them, with commas."),
        ("severityLevel" = Option<String>, Query, description = "`1` to `5`, or `ALL`."),
        ("severityLevels" = Option<String>, Query, description = "Several of them, with commas."),
        ("startTime" = Option<i64>, Query, description = "With `endTime`, only alerts that began from then on, in milliseconds since 1970."),
        ("endTime" = Option<i64>, Query, description = "Until when."),
        ("searchString" = Option<String>, Query, description = "Words in the names of the detector and the trigger."),
        ("sortString" = Option<String>, Query, description = "The field to sort by, `start_time` by default."),
        ("sortOrder" = Option<String>, Query, description = "`asc` or `desc`."),
        ("size" = Option<usize>, Query, description = "How many, 20 by default."),
        ("startIndex" = Option<usize>, Query, description = "The first.")
    ),
    responses(
        (status = 200, description = "`alerts` and `total_alerts`."),
        (status = 404, description = "No such detector.")
    )
)]
pub async fn alerts(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, ALERT_PARAMS)?;
    let kept = store::read(&state).await?;
    let body = picked(&query, &kept, find::alerts)?;
    let api = state.node.alerting.api()?;
    let (alerts, total) = found(&api, &OF_DETECTORS, &body).await?;
    let alerts: Vec<Value> = alerts.iter().map(find::alert).collect();
    let answer = json!({"alerts": alerts, "total_alerts": total});
    Ok(render::json(&answer, pretty))
}

/// Handles `GET /_plugins/_security_analytics/findings/_search`: which documents matched rules, each as this user may read
/// it.
///
/// # Errors
///
/// 400 for a parameter that cannot be used, 404 without such a detector.
#[utoipa::path(
    get,
    path = "/_plugins/_security_analytics/findings/_search",
    params(
        ("detector_id" = Option<String>, Query, description = "Only of this detector."),
        ("detectorType" = Option<String>, Query, description = "Only of detectors for this type of logs, such as `linux`."),
        ("findingIds" = Option<String>, Query, description = "Only these, with commas."),
        ("severity" = Option<String>, Query, description = "Only of rules with this level, such as `high`."),
        ("startTime" = Option<i64>, Query, description = "With `endTime`, only what was found from then on, in milliseconds since 1970."),
        ("endTime" = Option<i64>, Query, description = "Until when."),
        ("searchString" = Option<String>, Query, description = "Words in the names of the detector, the index and the rules."),
        ("sortString" = Option<String>, Query, description = "The field to sort by, `timestamp` by default."),
        ("sortOrder" = Option<String>, Query, description = "`asc` or `desc`."),
        ("size" = Option<usize>, Query, description = "How many, 20 by default."),
        ("startIndex" = Option<usize>, Query, description = "The first.")
    ),
    responses(
        (status = 200, description = "`findings` and `total_findings`."),
        (status = 404, description = "No such detector.")
    )
)]
pub async fn findings(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, FINDING_PARAMS)?;
    let kept = store::read(&state).await?;
    let body = picked(&query, &kept, find::findings)?;
    let user = caller.map(|caller| caller.0.0.user.clone());
    let found = findings::found(&state, &OF_DETECTORS, user.as_ref(), &body).await;
    let (findings, total) = found.map_err(OpenSearchError::from)?;
    let findings = findings.into_iter();
    let findings = findings.map(|(finding, documents)| find::finding(finding, &documents));
    let answer = json!({"total_findings": total, "findings": findings.collect::<Value>()});
    Ok(render::json(&answer, pretty))
}

/// Handles `POST /_plugins/_security_analytics/detectors/{id}/_acknowledge/alerts`: somebody takes care of the alerts.
///
/// # Errors
///
/// 400 without an alert, 404 without the detector.
#[utoipa::path(
    post,
    path = "/_plugins/_security_analytics/detectors/{id}/_acknowledge/alerts",
    params(("id" = String, Path, description = "The detector.")),
    responses(
        (status = 200, description = "The alerts under `acknowledged` and `failed`, and the ids of the others under `missing`."),
        (status = 400, description = "No alert is named."),
        (status = 404, description = "No such detector.")
    )
)]
pub async fn acknowledge(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["refresh"])?;
    let body = parse(&body)?;
    let named = body["alerts"].as_array().into_iter().flatten();
    let mut named: Vec<String> = named
        .filter_map(|id| Some(id.as_str()?.to_owned()))
        .collect();
    named.sort_unstable();
    named.dedup();
    if named.is_empty() {
        let refusal = IndexError::validation("alert ids list cannot be empty");
        return Err(OpenSearchError::from(refusal).into());
    }
    let kept = store::read(&state).await?;
    let one = Whose::One(&id).pick(types(&kept).into_iter());
    one.map_err(OpenSearchError::from)?;
    let field = ("monitor_id", &named[..]);
    let (before, done) = take_care(&state, &OF_DETECTORS, &id, field).await?;
    let is_done = |id: &str| {
        done["success"]
            .as_array()
            .is_some_and(|done| done.iter().any(|one| one == id))
    };
    let mut acknowledged = Vec::new();
    for alert in before.iter().filter(|alert| is_done(&alert.id)) {
        let mut alert = serde_json::to_value(alert)
            .map_err(|err| OpenSearchError::illegal_argument(err.to_string()))?;
        // It is written once, and then this is the first change.
        alert["version"] = json!(1);
        acknowledged.push(find::alert(&alert));
    }
    let missing: Vec<&String> = named.iter().filter(|id| !is_done(id)).collect();
    let answer = json!({"acknowledged": acknowledged, "failed": [], "missing": missing});
    Ok(render::json(&answer, pretty))
}

/// The search that `make` writes for what `query` asks of its detectors.
fn picked(
    query: &Params,
    kept: &Monitors,
    make: impl Fn(&[(String, String)], &[&str], i64) -> Result<Value, edgewit_siem::Refusal>,
) -> Result<Value, OpenSearchError> {
    let detectors = Whose::of(query).pick(types(kept).into_iter())?;
    Ok(make(query, &detectors, now_millis())?)
}

/// The ids of all detectors, and the types of the logs they are for.
fn types(kept: &Monitors) -> Vec<(&str, &str)> {
    let detectors = kept.detectors.iter();
    let types = detectors.map(|(id, stored)| {
        let log_type = stored.monitor["detector_type"].as_str();
        (id.as_str(), log_type.unwrap_or_default())
    });
    types.collect()
}
