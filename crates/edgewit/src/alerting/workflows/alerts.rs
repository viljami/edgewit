//! The alerts of the workflows.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_alerting::{Refusal, find};
use serde_json::{Value, json};

use crate::{
    alerting::{Params, alerts, kept::OF_MONITORS, store},
    error::OpenSearchError,
    params, render,
    state::AppState,
};

const PARAMS: &[&str] = &[
    "workflowIds",
    "alertIds",
    "getAssociatedAlerts",
    "alertState",
    "severityLevel",
    "searchString",
    "size",
    "startIndex",
    "sortString",
    "sortOrder",
    "missing",
];

/// Handles `GET /_plugins/_alerting/workflows/alerts`: the alerts of workflows that the parameters ask for.
///
/// # Errors
///
/// 400 for a parameter that cannot be used.
#[utoipa::path(
    get,
    path = "/_plugins/_alerting/workflows/alerts",
    params(
        ("workflowIds" = Option<String>, Query, description = "Only of these workflows, with commas between them."),
        ("alertIds" = Option<String>, Query, description = "Only these alerts."),
        ("getAssociatedAlerts" = Option<bool>, Query, description = "Whether to show the alerts of their monitors too."),
        ("alertState" = Option<String>, Query, description = "`ACTIVE`, `ACKNOWLEDGED`, `COMPLETED`, `DELETED` or `ALL`."),
        ("severityLevel" = Option<String>, Query, description = "`1` to `5`, or `ALL`."),
        ("searchString" = Option<String>, Query, description = "Words in the names of the workflow and the trigger."),
        ("sortString" = Option<String>, Query, description = "The field to sort by."),
        ("sortOrder" = Option<String>, Query, description = "`asc` or `desc`."),
        ("size" = Option<usize>, Query, description = "How many, 20 by default."),
        ("startIndex" = Option<usize>, Query, description = "The first.")
    ),
    responses((status = 200, description = "`alerts`, `associatedAlerts` and `totalAlerts`."))
)]
pub async fn list(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let body = find::of_workflows(&query).map_err(OpenSearchError::from)?;
    let api = state.node.alerting.api()?;
    let (found, total) = alerts::found(&api, &OF_MONITORS, &body).await?;
    let mut associated = Vec::new();
    // Java's own reading of a flag: anything but `true` is none.
    let wants = params::last(&query, "getAssociatedAlerts");
    if wants.is_some_and(|wants| wants.eq_ignore_ascii_case("true")) {
        let ids = found.iter().map(|alert| &alert["associated_alert_ids"]);
        let ids: Vec<&Value> = ids.filter_map(Value::as_array).flatten().collect();
        let body = json!({"query": {"terms": {"id": ids}}, "size": 10_000, "version": true});
        (associated, _) = alerts::found(&api, &OF_MONITORS, &body).await?;
    }
    let answer = json!({"alerts": found, "associatedAlerts": associated, "totalAlerts": total});
    Ok(render::json(&answer, pretty))
}

/// Handles `POST /_plugins/_alerting/workflows/{id}/_acknowledge/alerts`: somebody takes care of the alerts, so nothing
/// more is sent about them until they are over.
///
/// # Errors
///
/// 400 without an alert, 500 without the workflow, as in OpenSearch.
#[utoipa::path(
    post,
    path = "/_plugins/_alerting/workflows/{id}/_acknowledge/alerts",
    params(("id" = String, Path, description = "The workflow.")),
    responses(
        (status = 200, description = "The ids of the alerts under `success` and `failed`."),
        (status = 400, description = "No alert is named."),
        (status = 500, description = "No such workflow.")
    )
)]
pub async fn acknowledge(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["refresh"])?;
    let pretty = render::is_pretty(&query)?;
    let named = alerts::named(&body)?;
    if !store::read(&state).await?.workflows.contains_key(&id) {
        let refusal = Refusal {
            status: 500,
            cause: "org.opensearch.ResourceNotFoundException",
            reason: format!("No workflow found with id [{id}]"),
        };
        return Err(OpenSearchError::from(refusal).into());
    }
    let answer = alerts::take_care(&state, &OF_MONITORS, &id, ("workflow_id", &named))
        .await?
        .1;
    Ok(render::json(&answer, pretty))
}
