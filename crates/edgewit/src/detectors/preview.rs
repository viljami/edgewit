//! `_preview`: what a detector would say of documents that are there. It stores nothing.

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
    entity::Entity,
    model::Model,
    result::Of,
    row::{self, Row},
    search,
};
use serde_json::{Value, json};

use super::{
    Params, Who,
    access::Access,
    check, checked,
    learning::{Empty, rows},
    parse, store, user,
    written::with_ids,
};
use crate::{error::OpenSearchError, indices::blocking, render, state::AppState};

/// How many entities it shows, as in OpenSearch.
const MOST_ENTITIES: usize = 5;

/// How many intervals it looks at. OpenSearch takes a sample of more.
const MOST_ROWS: i64 = 10_000;

/// Handles `POST /_plugins/_anomaly_detection/detectors/_preview`: what the `detector` in the body, or the one with the
/// `detector_id`, would say of the documents from `period_start` to `period_end`.
///
/// # Errors
///
/// 400 for a detector or a period that cannot be used, and 404 for a detector that is not there.
#[utoipa::path(
    post,
    path = "/_plugins/_anomaly_detection/detectors/_preview",
    responses(
        (status = 200, description = "`anomaly_result`, with one of each interval, and the `anomaly_detector`."),
        (status = 400, description = "A detector or a period that cannot be used.")
    )
)]
pub async fn preview(
    State(state): State<AppState>,
    caller: Who,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let body = parse(&body)?;
    let id = body["detector_id"].as_str().map(str::to_owned);
    let answer = shown(&state, caller, id, &body).await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `POST /_plugins/_anomaly_detection/detectors/{id}/_preview`: that of a stored detector.
///
/// # Errors
///
/// Those of `POST /_plugins/_anomaly_detection/detectors/_preview`.
#[utoipa::path(
    post,
    path = "/_plugins/_anomaly_detection/detectors/{id}/_preview",
    params(("id" = String, Path, description = "The detector.")),
    responses(
        (status = 200, description = "`anomaly_result`, with one of each interval, and the `anomaly_detector`."),
        (status = 404, description = "No such detector.")
    )
)]
pub async fn preview_stored(
    State(state): State<AppState>,
    caller: Who,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let answer = shown(&state, caller, Some(id), &parse(&body)?).await?;
    Ok(render::json(&answer, pretty))
}

async fn shown(
    state: &AppState,
    caller: Who,
    id: Option<String>,
    body: &Value,
) -> Result<Value, OpenSearchError> {
    let time = |name: &str| body[name].as_i64();
    let (Some(start), Some(end)) = (time("period_start"), time("period_end")) else {
        let reason = "Must set both period start and end date with epoch of milliseconds";
        return Err(Refusal::bad(reason).into());
    };
    if start >= end {
        return Err(Refusal::bad("Period start date should be before end date").into());
    }
    let (mut detector, updated) = match (&id, &body["detector"]) {
        (_, detector @ Value::Object(_)) => (Definition::parse(detector)?, now()),
        (Some(id), _) => {
            let stored = store::read(&state.node, Purpose::Detect).await?;
            let entry = stored.detectors.get(id).ok_or_else(|| {
                Refusal::status(404, format!("Can't find anomaly detector with id:{id}"))
            })?;
            let updated = entry.detector["last_update_time"].as_i64();
            (entry.definition()?, updated.unwrap_or_default())
        }
        _ => return Err(Refusal::bad("Must set detector id or detector").into()),
    };
    with_ids(&mut detector)?;
    let user = user(&state.node, caller)?;
    check::authorized(&state.node, user.as_ref(), &detector)?;
    check::check(&state.engine, &detector)?;
    if detector.enabled().is_empty() {
        return Err(Refusal::bad("No enabled feature configured").into());
    }
    let every = detector.interval.millis();
    if (end - start) / every > MOST_ROWS {
        let reason =
            format!("A preview shows at most {MOST_ROWS} intervals, choose a shorter period");
        return Err(Refusal::bad(reason).into());
    }
    let access = Access::of(&state.engine, &state.node, user)?;
    let range = (start, end - (end - start) % every);
    let entities = if detector.is_parted() {
        let answer = access
            .search(&detector, &search::entities(&detector, range, None))
            .await?;
        let (found, _) = row::entities(&detector, &answer, range);
        found
            .into_iter()
            .take(MOST_ENTITIES)
            .map(|(entity, _)| Some(entity))
            .collect()
    } else {
        vec![None]
    };
    let mut streams = Vec::new();
    for entity in entities {
        let rows = rows(&access, &detector, entity.as_ref(), range, Empty::Counted).await?;
        streams.push((entity, rows));
    }
    let shown = detector.render(updated);
    let results = blocking(move || {
        let of = |(entity, rows): &(Option<Entity>, Vec<Row>)| {
            let of = Of {
                detector: &detector,
                id: id.as_deref(),
                entity: entity.as_ref(),
                model: None,
                task: None,
            };
            let mut model = Model::new(&detector, "preview");
            let judged = rows.iter().filter_map(|row| {
                let judged = model.take(&detector, row)?;
                Some(of.preview(row, &judged))
            });
            judged.collect::<Vec<Value>>()
        };
        Ok(streams.iter().flat_map(of).collect::<Vec<Value>>())
    });
    Ok(json!({"anomaly_result": results.await?, "anomaly_detector": shown}))
}
