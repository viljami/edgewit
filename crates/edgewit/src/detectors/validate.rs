//! `_validate`: whether a detector could be made, and whether there is enough for it to learn from.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::search::now;
use edgewit_detector::{
    Refusal,
    definition::{Definition, FEWEST_ROWS},
    period::Period,
    row, search,
};
use serde_json::{Value, json};

use super::{
    Params, Who,
    access::Access,
    api::with_ids,
    check::{self, NO_INDEX},
    checked, parse, user,
};
use crate::{error::OpenSearchError, render, state::AppState};

/// Handles `POST /_plugins/_anomaly_detection/detectors/_validate`: whether the detector in the body could be made.
///
/// # Errors
///
/// 400 for a body that cannot be read.
#[utoipa::path(
    post,
    path = "/_plugins/_anomaly_detection/detectors/_validate",
    responses((status = 200, description = "`{}`, or what is wrong with the detector."))
)]
pub async fn validate(
    state: State<AppState>,
    caller: Who,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    validate_part(state, caller, Path("detector".into()), uri, query, body).await
}

/// Handles `POST /_plugins/_anomaly_detection/detectors/_validate/{types}`: with `model`, also whether the documents are
/// enough to learn from.
///
/// # Errors
///
/// 400 for a body that cannot be read, or another type.
#[utoipa::path(
    post,
    path = "/_plugins/_anomaly_detection/detectors/_validate/{types}",
    params(("types" = String, Path, description = "`detector` or `model`, or both with a comma.")),
    responses((status = 200, description = "`{}`, or what is wrong with the detector or its model."))
)]
pub async fn validate_part(
    State(state): State<AppState>,
    caller: Who,
    Path(types): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    if types
        .split(',')
        .any(|kind| !matches!(kind, "detector" | "model"))
    {
        return Err(
            OpenSearchError::illegal_argument("The given validation type doesn't exist").into(),
        );
    }
    let body = parse(&body)?;
    let user = user(&state.node, caller)?;
    let issue = |refusal: Refusal| {
        let part = refusal
            .issue
            .ok_or_else(|| OpenSearchError::from(refusal.clone()))?;
        let message = match refusal.kind {
            NO_INDEX => "index does not exist".to_owned(),
            _ => refusal.reason,
        };
        Ok::<_, OpenSearchError>(render::json(
            &json!({"detector": {part: {"message": message}}}),
            pretty,
        ))
    };
    let mut detector = match Definition::parse(&body) {
        Ok(detector) => detector,
        Err(refusal) => return Ok(issue(refusal)?),
    };
    with_ids(&mut detector)?;
    check::authorized(&state.node, user.as_ref(), &detector)?;
    if let Err(refusal) = check::check(&state.engine, &detector) {
        return Ok(issue(refusal)?);
    }
    let access = Access::of(&state.engine, &state.node, user).map_err(OpenSearchError::from)?;
    let empty = check::empty_features(&access, &detector).await?;
    if !empty.is_empty() {
        const EMPTY: &str = "Feature has an invalid query returning empty aggregated data";
        let subs: serde_json::Map<String, Value> = empty
            .iter()
            .map(|name| (name.clone(), json!(EMPTY)))
            .collect();
        let message = format!("{EMPTY}: {}", empty.join(", "));
        let shown = json!({"message": message, "sub_issues": subs});
        return Ok(render::json(
            &json!({"detector": {"feature_attributes": shown}}),
            pretty,
        ));
    }
    let answer = if types.contains("model") {
        model(&access, &detector).await?
    } else {
        json!({})
    };
    Ok(render::json(&answer, pretty))
}

/// What the documents are short of for the models of `detector`.
async fn model(access: &Access, detector: &Definition) -> Result<Value, OpenSearchError> {
    let issue = |part: &str, message: String| Ok(json!({"model": {part: {"message": message}}}));
    let answer = access
        .search(detector, &search::times(detector, None))
        .await;
    let Some((_, newest)) = search::found_times(&answer.map_err(OpenSearchError::from)?) else {
        return issue(
            "filter_query",
            "There is no data that the filter query finds".into(),
        );
    };
    let now = now();
    let late = now - newest - detector.delay.millis();
    if late > detector.interval.millis() {
        let minutes = (now - newest).div_euclid(60_000) + 1;
        let message = format!(
            "Latest seen data point is at least {minutes} minutes ago. Consider changing window delay to at least \
             {minutes} minutes."
        );
        return Ok(json!({"model": {"window_delay": {
            "message": message, "suggested_value": Period::minutes(minutes).render()
        }}}));
    }
    let every = detector.interval.millis();
    let end = newest - newest.rem_euclid(every);
    let wanted = detector.history.max(FEWEST_ROWS);
    let start = end - i64::try_from(wanted).unwrap_or_default() * every;
    let mut found = 0;
    let mut at = start;
    while at < end {
        let to = end.min(at + search::MOST_ROWS * every);
        let answer = access
            .search(detector, &search::rows(detector, None, (at, to)))
            .await;
        let answer = answer.map_err(OpenSearchError::from)?;
        let rows = row::rows(detector, &answer, (at, to));
        found += rows.iter().filter(|row| !row.values.is_empty()).count();
        at = to;
    }
    if found < FEWEST_ROWS {
        let message = format!(
            "The data is too sparse with this interval: {found} of the last {wanted} intervals have documents, and \
             {FEWEST_ROWS} are needed. Consider a longer interval."
        );
        return issue("detection_interval", message);
    }
    Ok(json!({}))
}
