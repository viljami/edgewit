//! Writing detectors: `POST /_plugins/_anomaly_detection/detectors`, and `GET`, `PUT` and `DELETE` of one.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::Response,
};
use edgewit_detector::{Refusal, definition::Purpose, task::Task};

use super::{
    Params, Who, checked, store,
    written::{self, generate, idle, requested, write, written},
};
use crate::{error::OpenSearchError, params, render, state::AppState};

const WRITE_PARAMS: &[&str] = &["refresh", "if_seq_no", "if_primary_term"];

/// Handles `POST /_plugins/_anomaly_detection/detectors`: makes a detector, which searches with the permissions of this
/// user.
///
/// # Errors
///
/// 400 for a detector that cannot be used, 403 when the user may not search its indices, 404 for an index that is not
/// there, 409 when the name is taken.
#[utoipa::path(
    post,
    path = "/_plugins/_anomaly_detection/detectors",
    responses(
        (status = 201, description = "The detector, with its `_id`."),
        (status = 400, description = "A detector that cannot be used."),
        (status = 409, description = "The name is taken.")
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
    let (detector, user) = requested(&state, Purpose::Detect, caller, &body).await?;
    let id = generate()?;
    let written = store::edit(&state, Purpose::Detect, move |stored| {
        write(stored, &id, (detector, user), false).map(|entry| written(&id, entry))
    });
    let mut response = render::json(&written.await?, pretty);
    *response.status_mut() = StatusCode::CREATED;
    Ok(response)
}

/// Handles `PUT /_plugins/_anomaly_detection/detectors/{id}`: replaces a detector that does not run. When it looks at
/// something else then, it learns anew.
///
/// # Errors
///
/// Those of `POST`, 400 when it runs or changed since `if_seq_no`, and 404 without the id.
#[utoipa::path(
    put,
    path = "/_plugins/_anomaly_detection/detectors/{id}",
    params(("id" = String, Path, description = "The detector.")),
    responses(
        (status = 200, description = "The detector."),
        (status = 400, description = "A detector that cannot be used, or one that runs."),
        (status = 404, description = "No such detector.")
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
    store::read(&state.node, Purpose::Detect)
        .await?
        .get(&id)
        .map_err(OpenSearchError::from)?;
    let (detector, user) = requested(&state, Purpose::Detect, caller, &body).await?;
    let written = store::edit(&state, Purpose::Detect, move |stored| {
        let old = stored.get(&id)?;
        if expected.is_some_and(|expected| expected.parse() != Ok(old.seq_no)) {
            let reason = format!("There was a problem updating the config:[{id}]");
            return Err(Refusal::status(400, reason));
        }
        idle(&id, old)?;
        write(stored, &id, (detector, user), true).map(|entry| written(&id, entry))
    });
    Ok(render::json(&Box::pin(written).await?, pretty))
}

/// Handles `GET /_plugins/_anomaly_detection/detectors/{id}`: a detector, with `job=true` its job and with `task=true`
/// how far it is.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    get,
    path = "/_plugins/_anomaly_detection/detectors/{id}",
    params(
        ("id" = String, Path, description = "The detector."),
        ("job" = Option<bool>, Query, description = "Whether to show its job."),
        ("task" = Option<bool>, Query, description = "Whether to show how far it is.")
    ),
    responses(
        (status = 200, description = "The detector."),
        (status = 404, description = "No such detector.")
    )
)]
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["job", "task", "version"])?;
    let stored = store::read(&state.node, Purpose::Detect).await?;
    let entry = stored.get(&id).map_err(OpenSearchError::from)?;
    let mut shown = written(&id, entry);
    if params::boolean(&query, "job")? == Some(true)
        && let Some(job) = entry.show_job(&id)
    {
        shown["anomaly_detector_job"] = job;
    }
    if params::boolean(&query, "task")? == Some(true) {
        let mut put = |name: &str, task: Option<&Task>| {
            if let Some(task) = task {
                shown[name] = task.render(&id);
            }
        };
        put("realtime_task", entry.live.as_ref());
        put("historical_analysis_task", entry.past.as_ref());
    }
    Ok(render::json(&shown, pretty))
}

/// Handles `DELETE /_plugins/_anomaly_detection/detectors/{id}`: deletes a detector that does not run and what it knows,
/// not its results.
///
/// # Errors
///
/// 400 for one that runs, 404 without the id.
#[utoipa::path(
    delete,
    path = "/_plugins/_anomaly_detection/detectors/{id}",
    params(("id" = String, Path, description = "The detector.")),
    responses(
        (status = 200, description = "It is gone, as in the answer to deleting a document."),
        (status = 400, description = "It runs."),
        (status = 404, description = "No such detector.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["refresh"])?;
    let answer = written::delete(&state, Purpose::Detect, id).await?;
    Ok(render::json(&answer, pretty))
}
