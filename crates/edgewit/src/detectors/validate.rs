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
    advise::{Of, minutes_up},
    definition::{Definition, Purpose},
    period::Period,
};
use serde_json::{Value, json};

use super::{
    Params, Who,
    access::Access,
    advise,
    check::{self, NO_INDEX},
    checked, parse, store, user,
    written::{fits, with_ids},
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
    let answer = answer(&state, Purpose::Detect, caller, (&types, &body)).await?;
    Ok(render::json(&answer, pretty))
}

/// What `_validate/{types}` answers about the detector or the forecaster in `body`.
pub(crate) async fn answer(
    state: &AppState,
    purpose: Purpose,
    caller: Who,
    (types, body): (&str, &[u8]),
) -> Result<Value, OpenSearchError> {
    let body = parse(body)?;
    let noun = purpose.noun();
    let has = |kind: &str| types.split(',').any(|given| given == kind);
    if !has(noun) && !has("model") {
        let reason = "The given validation type doesn't exist";
        return Err(Refusal {
            status: 500,
            kind: "illegal_state_exception",
            ..Refusal::bad(reason)
        }
        .into());
    }
    let user = user(&state.node, caller)?;
    let issue = |refusal: Refusal| {
        let part = refusal
            .issue
            .ok_or_else(|| OpenSearchError::from(refusal.clone()))?;
        let message = match refusal.kind {
            NO_INDEX => "index does not exist".to_owned(),
            _ => refusal.reason,
        };
        Ok(json!({(noun): {(part): {"message": message}}}))
    };
    let mut detector = match Definition::of(purpose, &body) {
        Ok(detector) => detector,
        Err(refusal) => return issue(refusal),
    };
    if purpose == Purpose::Forecast && body[purpose.interval()].is_null() {
        let reason = "Forecast interval should be set";
        return issue(Refusal::issue(purpose.interval(), reason));
    }
    with_ids(&mut detector)?;
    check::authorized(&state.node, user.as_ref(), &detector)?;
    if let Err(refusal) = check::check(&state.engine, &detector) {
        return issue(refusal);
    }
    let access = Access::to(purpose, (&state.engine, &state.node), user)?;
    let fits = {
        let stored = store::read(&state.node, purpose).await?;
        fits(&stored, "", &detector, false)
    };
    if let Err(refusal) = fits {
        return issue(refusal);
    }
    if purpose == Purpose::Detect {
        let empty = check::empty_features(&access, &detector).await?;
        if !empty.is_empty() {
            return Ok(json!({(noun): {"feature_attributes": nothing(&empty)}}));
        }
    } else if let Err(refusal) = check::of_forecaster(&access, &detector).await? {
        return issue(refusal);
    }
    if has("model") {
        model(&access, &detector).await
    } else {
        Ok(json!({}))
    }
}

/// What is wrong with the features `empty`, which find nothing.
fn nothing(empty: &[String]) -> Value {
    const EMPTY: &str = "Feature has an invalid query returning empty aggregated data";
    let subs = empty.iter().map(|name| (name.clone(), json!(EMPTY)));
    let subs: serde_json::Map<String, Value> = subs.collect();
    json!({"message": format!("{EMPTY}: {}", empty.join(", ")), "sub_issues": subs})
}

/// What the documents are short of for the models of `detector`.
async fn model(access: &Access, detector: &Definition) -> Result<Value, OpenSearchError> {
    let issue = |part: &str, message: &str| json!({"model": {(part): {"message": message}}});
    let Some(newest) = advise::newest(access, detector, false).await? else {
        let message = "There isn't enough historical data found with current timefield selected.";
        return Ok(issue("time_field", message));
    };
    let ago = now() - newest.time;
    let late = (ago > detector.delay.millis()).then(|| {
        let wait = Period::minutes(minutes_up(ago));
        let minutes = wait.interval;
        let message = format!(
            "Latest seen data point is at least {minutes} minutes ago. Consider changing window delay to at least \
             {minutes} minutes."
        );
        json!({"model": {"window_delay": {"message": message, "suggested_value": wait.render()}}})
    });
    if let Some(minutes) = advise::interval(access, detector, &newest).await? {
        let interval = Period::minutes(minutes);
        if detector.interval.millis() >= interval.millis() {
            return Ok(late.unwrap_or_else(|| json!({})));
        }
        let message = format!(
            "The selected interval might collect sparse data. Consider changing interval length to: {interval}"
        );
        return Ok(json!({"model": {(detector.purpose.interval()): {
            "message": message, "suggested_value": interval.render()
        }}}));
    }
    let sparse = [
        (Of::All, "indices", SPARSE),
        (
            Of::Filtered(None),
            "filter_query",
            "Data is too sparse after data filter is applied. Consider changing the data filter",
        ),
        (
            Of::Filtered(newest.entity.as_ref()),
            "category_field",
            "Data is most likely too sparse with the given category fields. Consider revising category field/s or \
             ingesting more data.",
        ),
    ];
    let times = (detector.interval.millis(), newest.time);
    for (of, part, message) in sparse {
        if !advise::is_enough(access, detector, of, times).await? {
            return Ok(issue(part, message));
        }
    }
    Ok(late.unwrap_or_else(|| issue("indices", SPARSE)))
}

const SPARSE: &str = "Source index data is potentially too sparse for model training. Consider changing interval \
                      length or ingesting more data";
