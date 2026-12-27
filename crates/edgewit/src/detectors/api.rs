//! Writing detectors: `POST /_plugins/_anomaly_detection/detectors`, and `GET`, `PUT` and `DELETE` of one.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::Response,
};
use edgewit_core::{id, search::now};
use edgewit_detector::{Refusal, definition::Definition, task::Task};
use edgewit_security::user::User;
use serde_json::{Value, json};

use super::{
    Params, Who,
    access::Access,
    check, checked, parse,
    store::{self, Entry, Stored},
    user,
};
use crate::{error::OpenSearchError, params, render, state::AppState};

/// The index that OpenSearch keeps detectors in, which its answers name.
pub(super) const INDEX: &str = ".opendistro-anomaly-detectors";

/// How many detectors there can be, without categories and with some, as in OpenSearch.
const MOST: (usize, usize) = (1000, 10);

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
    let (detector, user) = requested(&state, caller, &body).await?;
    let id = generate()?;
    let written = store::edit(&state, move |stored| {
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
    store::read(&state.node)
        .await?
        .get(&id)
        .map_err(OpenSearchError::from)?;
    let (detector, user) = requested(&state, caller, &body).await?;
    let written = store::edit(&state, move |stored| {
        let old = stored.get(&id)?;
        if expected.is_some_and(|expected| expected.parse() != Ok(old.seq_no)) {
            let reason = format!("There was a problem updating the config:[{id}]");
            return Err(Refusal::status(400, reason));
        }
        idle(&id, old)?;
        write(stored, &id, (detector, user), true).map(|entry| written(&id, entry))
    });
    Ok(render::json(&written.await?, pretty))
}

/// The detector in `body`, which can be used, and who wrote it.
async fn requested(
    state: &AppState,
    caller: Who,
    body: &[u8],
) -> Result<(Definition, Option<User>), OpenSearchError> {
    let mut detector = Definition::parse(&parse(body)?)?;
    with_ids(&mut detector)?;
    let user = user(&state.node, caller)?;
    check::authorized(&state.node, user.as_ref(), &detector)?;
    check::check(&state.engine, &detector)?;
    let access = Access::of(&state.engine, &state.node, user.clone())?;
    let empty = check::empty_features(&access, &detector).await?;
    if !empty.is_empty() {
        let reason = format!(
            "Validation failed for feature(s) of detector {} Exceptions: [Feature has an invalid query returning empty \
             aggregated data: {}]",
            detector.name,
            empty.join(", ")
        );
        return Err(Refusal::status(400, reason).into());
    }
    Ok((detector, user))
}

/// Gives the features ids that have none.
pub(super) fn with_ids(detector: &mut Definition) -> Result<(), OpenSearchError> {
    let missing = detector
        .features
        .iter()
        .filter(|feature| feature.id.is_none());
    let ids: Vec<String> = missing.map(|_| generate()).collect::<Result<_, _>>()?;
    let mut ids = ids.into_iter();
    detector.name_features(|| ids.next().unwrap_or_default());
    Ok(())
}

pub(super) fn generate() -> Result<String, OpenSearchError> {
    let id = id::generate();
    id.map_err(|err| Refusal::status(500, err.to_string()).into())
}

/// Stores the detector `id` that a user wrote, as a new one or in place of the one there `is`.
fn write<'a>(
    stored: &'a mut Stored,
    id: &str,
    (new, user): (Definition, Option<User>),
    is: bool,
) -> Result<&'a Entry, Refusal> {
    let others = || stored.detectors.iter().filter(|(other, _)| *other != id);
    if others().any(|(_, other)| other.detector["name"] == new.name.as_str()) {
        let name = &new.name;
        let reason = format!(
            "Cannot create anomaly detector with name [{name}] as it's already used by another detector"
        );
        return Err(Refusal::status(409, reason));
    }
    let same = others().filter(|(_, other)| other.detector["detector_type"] == new.kind());
    let most = if new.is_parted() { MOST.1 } else { MOST.0 };
    if !is && same.count() >= most {
        let what = if new.is_parted() {
            "multi-entity"
        } else {
            "single-entity"
        };
        let reason = format!("Can't create more than {most} {what} anomaly detectors.");
        return Err(Refusal::status(400, reason));
    }
    let now = now();
    let old = stored.detectors.get(id).cloned();
    let since = match old.as_ref().map(|old| (old.since, old.definition())) {
        Some((since, Ok(old))) if !old.is_other_stream(&new) => since,
        _ => now,
    };
    let entry = Entry {
        version: old.as_ref().map_or(0, |old| old.version),
        seq_no: 0,
        detector: new.render(now),
        user,
        since,
        job: old.as_ref().and_then(|old| old.job.clone()),
        live: old.as_ref().and_then(|old| old.live.clone()),
        past: old.and_then(|old| old.past),
    };
    Ok(stored.put(id, entry))
}

/// The answer to writing the detector `id`.
fn written(id: &str, entry: &Entry) -> Value {
    json!({
        "_id": id,
        "_version": entry.version,
        "_seq_no": entry.seq_no,
        "anomaly_detector": entry.detector,
        "_primary_term": 1,
    })
}

/// Checks that the detector `id` does nothing now.
fn idle(id: &str, entry: &Entry) -> Result<(), Refusal> {
    if entry.on_since().is_some() {
        return Err(Refusal::status(400, format!("Job is running: {id}")));
    }
    if entry.looks_back() {
        return Err(Refusal::status(400, "Historical is running"));
    }
    Ok(())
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
    let stored = store::read(&state.node).await?;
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
    let gone = id.clone();
    let answer = store::edit(&state, move |stored| {
        let entry = stored.get(&id)?;
        idle(&id, entry)?;
        let version = entry.version + 1;
        let seq_no = stored.next;
        stored.next += 1;
        stored.detectors.remove(&id);
        Ok(json!({
            "_index": INDEX,
            "_id": id,
            "_version": version,
            "result": "deleted",
            "forced_refresh": true,
            "_shards": {"total": 2, "successful": 1, "failed": 0},
            "_seq_no": seq_no,
            "_primary_term": 1,
        }))
    });
    let answer = answer.await?;
    if let Ok(access) = Access::of(&state.engine, &state.node, None) {
        tokio::spawn(async move { access.forget(&gone).await });
    }
    Ok(render::json(&answer, pretty))
}

#[cfg(test)]
mod tests;
