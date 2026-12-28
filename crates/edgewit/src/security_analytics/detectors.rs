//! The API of the detectors: `_plugins/_security_analytics/detectors`.

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::Response,
};
use edgewit_find::{Entry, Finder};
use edgewit_security::user::User;
use edgewit_siem::{
    Kind, Refusal,
    detector::{Detector, SINCE, shown},
};
use serde_json::{Value, json};

use super::{Hit, Params, change, checked, needs_search, new_id, watch::Watch};
use crate::{
    alerting::{
        monitors::checks::{authorized, begin, check_limits, check_watched, forget},
        parse,
        store::{self, Monitors, Stored},
    },
    error::OpenSearchError,
    render,
    security::{Caller, audit::now_millis},
    state::AppState,
};

/// The most detectors there can be, as many as monitors.
const MAX_DETECTORS: usize = 1000;

/// The index that OpenSearch keeps detectors in, which its answers name.
const INDEX: &str = ".opensearch-sap-detectors-config";

/// How a search looks through the detectors.
const DETECTORS: Finder = Finder {
    what: "detectors",
    prefix: "detector.",
    words: &["name"],
};

/// Handles `POST /_plugins/_security_analytics/detectors`: makes a detector, which looks at the documents that are written
/// from now on.
///
/// # Errors
///
/// 400 for a detector that cannot be used, 404 for an index that is not there, 403 when the user may not search it.
#[utoipa::path(
    post,
    path = "/_plugins/_security_analytics/detectors",
    responses(
        (status = 201, description = "The detector, with its `_id`."),
        (status = 400, description = "A detector that cannot be used."),
        (status = 404, description = "An index is not there.")
    )
)]
pub async fn create(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["refresh"])?;
    let kept = store::read(&state).await?;
    let (detector, watch, user) = requested(&state, caller, &kept, &body)?;
    let id = new_id()?;
    // So that the job does not run it before it is known where that starts.
    let busy = state.node.alerting.busy(&id);
    let _busy = busy.lock().await;
    begin(&state, &id, &watch.monitor, &[]).await?;
    let answer = change(&state, move |kept| {
        if kept.detectors.len() >= MAX_DETECTORS {
            let reason = format!("There can be at most {MAX_DETECTORS} detectors");
            return Err(Refusal::bad(reason));
        }
        Ok(put(kept, &id, 1, &detector, user))
    })
    .await?;
    let mut response = render::json(&answer, pretty);
    *response.status_mut() = StatusCode::CREATED;
    Ok(response)
}

/// Handles `PUT /_plugins/_security_analytics/detectors/{id}`: replaces a detector, which then searches as this user.
///
/// # Errors
///
/// Those of `POST`; 404 without the id.
#[utoipa::path(
    put,
    path = "/_plugins/_security_analytics/detectors/{id}",
    params(("id" = String, Path, description = "The detector.")),
    responses(
        (status = 200, description = "The detector."),
        (status = 404, description = "No such detector, or an index is not there.")
    )
)]
pub async fn update(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["refresh"])?;
    let busy = state.node.alerting.busy(&id);
    let _busy = busy.lock().await;
    let kept = store::read(&state).await?;
    let old = kept.detectors.get(&id).ok_or_else(|| missing(&id));
    let old = old.map_err(OpenSearchError::from)?;
    let before = Detector::read(&old.monitor).map_err(OpenSearchError::from)?;
    let (detector, watch, user) = requested(&state, caller, &kept, &body)?;
    begin(&state, &id, &watch.monitor, &before.indices).await?;
    let detector = detector.replacing(&before);
    let answer = change(&state, move |kept| {
        let old = kept.detectors.get(&id).ok_or_else(|| missing(&id))?;
        let version = old.version + 1;
        Ok(put(kept, &id, version, &detector, user))
    })
    .await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `DELETE /_plugins/_security_analytics/detectors/{id}`. Its alerts go into the history.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    delete,
    path = "/_plugins/_security_analytics/detectors/{id}",
    params(("id" = String, Path, description = "The detector.")),
    responses(
        (status = 200, description = "`_id` and `_version`."),
        (status = 404, description = "No such detector.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["refresh"])?;
    let gone = id.clone();
    let removed = change(&state, move |kept| {
        let removed = kept.detectors.remove(&gone).ok_or_else(|| missing(&gone))?;
        kept.next += 1;
        Ok(removed)
    })
    .await?;
    forget(&state, std::slice::from_ref(&id)).await?;
    let answer = json!({"_id": id, "_version": removed.version});
    Ok(render::json(&answer, pretty))
}

/// Handles `GET /_plugins/_security_analytics/detectors/{id}`.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    get,
    path = "/_plugins/_security_analytics/detectors/{id}",
    params(("id" = String, Path, description = "The detector.")),
    responses(
        (status = 200, description = "The detector."),
        (status = 404, description = "No such detector.")
    )
)]
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["version"])?;
    let kept = store::read(&state).await?;
    let stored = kept.detectors.get(&id);
    let stored = stored.ok_or_else(|| {
        OpenSearchError::from(Refusal::new(404, Kind::Wrapped, "Detector not found."))
    })?;
    Ok(render::json(&answer(&id, stored), pretty))
}

/// Handles `POST /_plugins/_security_analytics/detectors/_search`: finds detectors with a query over their fields.
///
/// # Errors
///
/// 400 for a query that is not supported here.
#[utoipa::path(
    post,
    path = "/_plugins/_security_analytics/detectors/_search",
    responses(
        (status = 200, description = "The detectors as search hits."),
        (status = 400, description = "A query that is not supported here.")
    )
)]
pub async fn search(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    needs_search(&body)?;
    let kept = store::read(&state).await?.detectors.into_iter();
    let kept = kept.map(|(id, stored)| {
        let source = stored.monitor;
        let hit = Hit {
            version: stored.version,
            seq_no: stored.seq_no,
        };
        (Entry { id, source }, hit)
    });
    let answer = super::search(&DETECTORS, INDEX, &body, kept.collect())?;
    Ok(render::json(&answer, pretty))
}

/// The detector in `body`, ready to run, and the user it searches as.
fn requested(
    state: &AppState,
    caller: Option<Extension<Caller>>,
    kept: &Monitors,
    body: &[u8],
) -> Result<(Detector, Watch, Option<User>), OpenSearchError> {
    state.engine.check_since("security analytics", SINCE)?;
    let body = parse(body)?;
    let mut without_id = None;
    let detector = Detector::parse(&body, now_millis(), &mut || {
        new_id().unwrap_or_else(|err| {
            without_id = Some(err);
            String::new()
        })
    });
    if let Some(err) = without_id {
        return Err(err);
    }
    let detector = detector?;
    check_watched(&state.engine, &detector.indices).map_err(|err| {
        if err.status() != StatusCode::NOT_FOUND {
            return err;
        }
        let reason = format!("Indices not found {}", detector.indices.join(","));
        Refusal::new(404, Kind::Wrapped, reason).into()
    })?;
    let watch = Watch::new(&detector, &kept.rules)?;
    if watch.rules.is_empty() {
        let reason = "Detector cannot be created as no compatible rules were provided";
        return Err(Refusal::new(400, Kind::Status, reason).into());
    }
    check_limits(&watch.monitor)?;
    let user = authorized(state, caller, [&watch.monitor])?;
    Ok((detector, watch, user))
}

/// Keeps `detector` as the `version` of `id`, and answers what the API shows.
fn put(
    kept: &mut Monitors,
    id: &str,
    version: u64,
    detector: &Detector,
    user: Option<User>,
) -> Value {
    let stored = Stored {
        version,
        seq_no: kept.next,
        monitor: detector.source(),
        user,
        owners: None,
    };
    kept.next += 1;
    let answer = answer(id, &stored);
    kept.detectors.insert(id.to_owned(), stored);
    answer
}

fn answer(id: &str, stored: &Stored) -> Value {
    json!({"_id": id, "_version": stored.version, "detector": shown(&stored.monitor)})
}

fn missing(id: &str) -> Refusal {
    Refusal::new(
        404,
        Kind::Status,
        format!("Detector with {id} is not found"),
    )
}
