//! `_start` and `_stop`: a detector watches documents come in, or looks at old ones once.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::search::now;
use edgewit_detector::{
    Refusal,
    definition::{Definition, Purpose},
    task::{State as Doing, Task},
};
use serde_json::{Value, json};

use super::{
    Params, checked, parse,
    store::{self, Job, Stored},
    written::generate,
};
use crate::{params, render, state::AppState};

/// How many detectors look at old documents at once, as in OpenSearch.
const MOST_LOOK_BACK: usize = 10;

/// Handles `POST /_plugins/_anomaly_detection/detectors/{id}/_start`: the detector watches documents come in from now on.
/// With `start_time` and `end_time` in the body, it looks at the documents between them once.
///
/// # Errors
///
/// 200 with an error when it does so already, as in OpenSearch, 400 when it has no feature, 404 without the id.
#[utoipa::path(
    post,
    path = "/_plugins/_anomaly_detection/detectors/{id}/_start",
    params(("id" = String, Path, description = "The detector.")),
    responses(
        (status = 200, description = "The `_id` of the detector, or of the task that looks at old documents."),
        (status = 400, description = "It runs already."),
        (status = 404, description = "No such detector.")
    )
)]
pub async fn start(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(
        &uri,
        &query,
        &["historical", "if_seq_no", "if_primary_term"],
    )?;
    let range = if body.is_empty() {
        None
    } else {
        Some(range(&parse(&body)?)?)
    };
    let task = generate()?;
    let answer = store::edit(&state, Purpose::Detect, move |stored| {
        begin(stored, &id, task, range)
    });
    Ok(render::json(&json!({"_id": answer.await?}), pretty))
}

/// The times in the body of a request to look at old documents.
fn range(body: &Value) -> Result<(i64, i64), crate::error::OpenSearchError> {
    let time = |name: &str| body[name].as_i64();
    match (time("start_time"), time("end_time")) {
        (Some(start), Some(end)) if start < end => Ok((start, end)),
        (Some(_), Some(_)) => {
            Err(Refusal::bad("Detection data range's end time must be after start time").into())
        }
        _ => Err(Refusal::bad("Detection data range's start and end time must not be null").into()),
    }
}

/// Checks that a detector has something to look at.
pub(crate) fn has_features(detector: &Definition) -> Result<(), Refusal> {
    if !detector.enabled().is_empty() {
        return Ok(());
    }
    let which = if detector.features.is_empty() {
        ""
    } else {
        "enabled "
    };
    let reason = format!("Can't start job as no {which}features configured");
    Err(Refusal::status(400, reason))
}

/// Turns the detector `id` on, with the new id `task`, or has it look at the documents of `range`. The id to answer.
pub(crate) fn begin(
    stored: &mut Stored,
    id: &str,
    task: String,
    range: Option<(i64, i64)>,
) -> Result<String, Refusal> {
    let look_back = stored
        .detectors
        .values()
        .filter(|entry| entry.looks_back())
        .count();
    let entry = stored.get_mut(id)?;
    has_features(&entry.definition()?)?;
    let now = now();
    let new = Task::new(task.clone(), entry.detector.clone(), range, now);
    if range.is_some() {
        if entry.looks_back() {
            return Err(Refusal::status(400, "Config is already running"));
        }
        if look_back >= MOST_LOOK_BACK {
            return Err(Refusal::status(400, "No available task slot"));
        }
        entry.past = Some(new);
        return Ok(task);
    }
    if entry.on_since().is_some() {
        let reason = format!("Anomaly detector job is already running: {id}");
        // OpenSearch gives this error the status of a success.
        return Err(Refusal::status(200, reason));
    }
    entry.job = Some(Job {
        enabled: now,
        disabled: None,
    });
    entry.live = Some(new);
    Ok(id.to_owned())
}

/// Has the forecaster `id` try itself with the new id `task`, in place of an earlier trial that still goes on. The id to
/// answer.
pub(crate) fn try_once(stored: &mut Stored, id: &str, task: String) -> Result<String, Refusal> {
    let missing = |_| Refusal::status(500, format!("Failed to run once forecaster {id}"));
    let entry = stored.get_mut(id).map_err(missing)?;
    if entry.on_since().is_some() {
        let reason = format!("Cannot run once {id} when real time job is running.");
        return Err(Refusal::status(409, reason));
    }
    has_features(&entry.definition()?)?;
    let forecaster = entry.detector.clone();
    entry.past = Some(Task::trial(task.clone(), forecaster, now()));
    Ok(task)
}

/// Handles `POST /_plugins/_anomaly_detection/detectors/{id}/_stop`: the detector watches no more, or with
/// `historical=true` it stops to look at old documents.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    post,
    path = "/_plugins/_anomaly_detection/detectors/{id}/_stop",
    params(
        ("id" = String, Path, description = "The detector."),
        ("historical" = Option<bool>, Query, description = "Whether to stop looking at old documents.")
    ),
    responses(
        (status = 200, description = "The `_id` of the detector, or of the task that looked at old documents."),
        (status = 404, description = "No such detector.")
    )
)]
pub async fn stop(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(
        &uri,
        &query,
        &["historical", "if_seq_no", "if_primary_term"],
    )?;
    let past = params::boolean(&query, "historical")? == Some(true);
    let answer = store::edit(&state, Purpose::Detect, move |stored| {
        end(stored, &id, past)
    });
    Ok(render::json(&json!({"_id": answer.await?}), pretty))
}

/// Turns the detector `id` off, or stops its look at the `past`. The id to answer.
pub(crate) fn end(stored: &mut Stored, id: &str, past: bool) -> Result<String, Refusal> {
    let entry = stored.get_mut(id)?;
    let now = now();
    let task = if past {
        &mut entry.past
    } else {
        &mut entry.live
    };
    if let Some(task) = task.as_mut().filter(|task| task.is_on()) {
        task.end(Doing::Stopped, None, now);
    } else if past {
        return Err(Refusal::status(404, "No running task found"));
    }
    if past {
        return Ok(entry
            .past
            .as_ref()
            .map(|task| task.id.clone())
            .unwrap_or_default());
    }
    match &mut entry.job {
        None => {}
        Some(job) if job.disabled.is_some() => {
            return Err(Refusal::status(
                200,
                format!("job is already stopped: {id}"),
            ));
        }
        Some(job) => job.disabled = Some(now),
    }
    Ok(id.to_owned())
}

#[cfg(test)]
mod tests;
