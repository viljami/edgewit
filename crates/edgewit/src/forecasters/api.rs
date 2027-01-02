//! Writing forecasters: `POST /_plugins/_forecast/forecasters`, and `GET`, `PUT` and `DELETE` of one.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::Response,
};
use edgewit_detector::Refusal;
use serde_json::{Value, json};

use super::{PURPOSE, Params, Who};
use crate::{
    detectors::{
        checked, store,
        written::{self, generate, idle, requested, write, written},
    },
    error::OpenSearchError,
    params, render,
    state::AppState,
};

const WRITE_PARAMS: &[&str] = &["refresh", "if_seq_no", "if_primary_term"];

/// Handles `POST /_plugins/_forecast/forecasters`: makes a forecaster, which searches with the permissions of this user.
///
/// # Errors
///
/// 400 or 500 for a forecaster that cannot be used, as OpenSearch has it, 403 when the user may not search its indices,
/// 404 for an index that is not there, 409 when the name is taken.
#[utoipa::path(
    post,
    path = "/_plugins/_forecast/forecasters",
    responses(
        (status = 201, description = "The forecaster, with its `_id`."),
        (status = 400, description = "A forecaster that cannot be used."),
        (status = 409, description = "The name is taken."),
        (status = 500, description = "A name or a field that does not fit.")
    )
)]
pub async fn create(
    State(state): State<AppState>,
    caller: Who,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, WRITE_PARAMS)?;
    let new = requested(&state, PURPOSE, caller, &body).await?;
    let id = format!("forecast-{}", generate()?);
    let written = store::edit(&state, PURPOSE, move |stored| {
        write(stored, &id, new, false).map(|entry| written(&id, entry))
    });
    let mut response = render::json(&written.await?, pretty);
    *response.status_mut() = StatusCode::CREATED;
    Ok(response)
}

/// Handles `PUT /_plugins/_forecast/forecasters/{id}`: replaces a forecaster that does not run.
///
/// # Errors
///
/// Those of `POST`, 400 when it runs or changed since `if_seq_no`, and 404 without the id.
#[utoipa::path(
    put,
    path = "/_plugins/_forecast/forecasters/{id}",
    params(("id" = String, Path, description = "The forecaster.")),
    responses(
        (status = 200, description = "The forecaster."),
        (status = 400, description = "A forecaster that cannot be used, or one that runs."),
        (status = 404, description = "No such forecaster.")
    )
)]
pub async fn update(
    State(state): State<AppState>,
    caller: Who,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, WRITE_PARAMS)?;
    let expected = params::last(&query, "if_seq_no").map(str::to_owned);
    store::read(&state.node, PURPOSE)
        .await?
        .get(&id)
        .map_err(OpenSearchError::from)?;
    let new = requested(&state, PURPOSE, caller, &body).await?;
    let written = store::edit(&state, PURPOSE, move |stored| {
        let old = stored.get(&id)?;
        idle(&id, old)?;
        if expected.is_some_and(|expected| expected.parse() != Ok(old.seq_no)) {
            let reason = format!("There was a problem updating the config:[{id}]");
            return Err(Refusal::status(400, reason));
        }
        write(stored, &id, new, true).map(|entry| written(&id, entry))
    });
    Ok(render::json(&Box::pin(written).await?, pretty))
}

/// Handles `GET /_plugins/_forecast/forecasters/{id}`: a forecaster, with `job=true` its job and with `task=true` how far
/// it is and its last test run.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    get,
    path = "/_plugins/_forecast/forecasters/{id}",
    params(
        ("id" = String, Path, description = "The forecaster."),
        ("job" = Option<bool>, Query, description = "Whether to show its job."),
        ("task" = Option<bool>, Query, description = "Whether to show how far it is, and its last test run.")
    ),
    responses(
        (status = 200, description = "The forecaster."),
        (status = 404, description = "No such forecaster.")
    )
)]
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["job", "task", "version"])?;
    let stored = store::read(&state.node, PURPOSE).await?;
    let entry = stored.get(&id).map_err(OpenSearchError::from)?;
    let mut shown = written(&id, entry);
    shown["rest_status"] = json!("OK");
    if params::boolean(&query, "job")? == Some(true) {
        shown["forecaster_job"] = json!(entry.show_job(&id));
    }
    if params::boolean(&query, "task")? == Some(true) {
        let show = |task: &Option<_>| {
            let task: Option<&edgewit_detector::task::Task> = task.as_ref();
            task.map_or(Value::Null, |task| task.render(&id))
        };
        shown["realtime_task"] = show(&entry.live);
        if shown["realtime_task"]["state"] == "STOPPED" {
            shown["realtime_task"]["state"] = json!("INACTIVE_STOPPED");
        }
        shown["run_once_task"] = show(&entry.past);
    }
    Ok(render::json(&shown, pretty))
}

/// Handles `DELETE /_plugins/_forecast/forecasters/{id}`: deletes a forecaster that does not run and what it knows, not
/// its forecasts.
///
/// # Errors
///
/// 400 for one that runs, 404 without the id.
#[utoipa::path(
    delete,
    path = "/_plugins/_forecast/forecasters/{id}",
    params(("id" = String, Path, description = "The forecaster.")),
    responses(
        (status = 200, description = "It is gone, as in the answer to deleting a document."),
        (status = 400, description = "It runs."),
        (status = 404, description = "No such forecaster.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["refresh"])?;
    let answer = written::delete(&state, PURPOSE, id).await?;
    Ok(render::json(&answer, pretty))
}
