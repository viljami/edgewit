//! What suits the documents of a detector or a forecaster, found with the searches of [`edgewit_detector::advise`]: how
//! long its intervals should be, how many to learn from and how long to wait. And `_suggest`, which answers that.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{catalog::parts, search::now};
use edgewit_detector::{
    Refusal,
    advise::{
        self, MINUTE, MOST_TRIES, Of,
        zoom::{self, Seen, Zoom},
    },
    definition::{Definition, Purpose},
    entity::Entity,
    period::Period,
    search,
};
use serde_json::{Value, json};

use super::{Params, Who, access::Access, checked, parse, user};
use crate::{error::OpenSearchError, internal::Failed, render, state::AppState};

/// Until when there are documents, and the entity to look at of a detector with categories.
pub(super) struct Newest {
    pub time: i64,
    pub entity: Option<Entity>,
}

/// The newest document of `detector`; `None` without one, or without an entity where there should be some. With
/// `until_now`, a time in the future counts as now.
pub(super) async fn newest(
    access: &Access,
    detector: &Definition,
    until_now: bool,
) -> Result<Option<Newest>, Failed> {
    let answer = access.search(detector, &advise::newest(detector)).await?;
    let Some((_, mut time)) = search::found_times(&answer) else {
        return Ok(None);
    };
    if until_now {
        time = time.min(now());
    }
    if !detector.is_parted() {
        return Ok(Some(Newest { time, entity: None }));
    }
    let answer = access
        .search(detector, &advise::entities(detector, time))
        .await?;
    let entity = advise::middle_of(detector, &answer);
    Ok(entity.map(|entity| Newest {
        time,
        entity: Some(entity),
    }))
}

/// The shortest interval, in minutes, with enough rows to learn from before the `newest` document.
pub(super) async fn interval(
    access: &Access,
    detector: &Definition,
    newest: &Newest,
) -> Result<Option<i64>, Failed> {
    let of = Of::Filtered(newest.entity.as_ref());
    let Some(mut minutes) = gap(access, detector, of).await? else {
        return Ok(None);
    };
    for _ in 0..MOST_TRIES {
        if is_enough(access, detector, of, (minutes * MINUTE, newest.time)).await? {
            return Ok(Some(minutes));
        }
        match advise::longer(minutes) {
            Some(longer) => minutes = longer,
            None => break,
        }
    }
    Ok(None)
}

/// How many minutes lie between documents.
async fn gap(access: &Access, detector: &Definition, of: Of<'_>) -> Result<Option<i64>, Failed> {
    let answer = access.search(detector, &zoom::first(detector, of)).await?;
    let Some(mut zoom) = Zoom::begin(&answer) else {
        return Ok(None);
    };
    loop {
        let answer = access.search(detector, &zoom.body(detector, of)).await?;
        match zoom.read(&answer) {
            Seen::Gap(gap) => return Ok(gap),
            Seen::Next(next) => zoom = next,
        }
    }
}

/// Whether intervals of `every` milliseconds have enough documents in a row before `newest`.
pub(super) async fn is_enough(
    access: &Access,
    detector: &Definition,
    of: Of<'_>,
    (every, newest): (i64, i64),
) -> Result<bool, Failed> {
    let search = advise::counts(detector, of, every, newest);
    let answer = access.search(detector, &search).await?;
    Ok(advise::enough(detector, &answer, every))
}

/// Handles `POST /_plugins/_anomaly_detection/detectors/_suggest/{types}`: what suits the documents of the detector in
/// the body: `detection_interval`, `history` or `window_delay`, or several of them with commas.
///
/// # Errors
///
/// 400 for a detector that cannot be read or no such type, 500 when there is nothing to suggest.
#[utoipa::path(
    post,
    path = "/_plugins/_anomaly_detection/detectors/_suggest/{types}",
    params(("types" = String, Path, description = "`detection_interval`, `history` or `window_delay`, with commas.")),
    responses(
        (status = 200, description = "An `interval`, a `history` or a `windowDelay`."),
        (status = 400, description = "A detector that cannot be read, or no such type."),
        (status = 500, description = "There are no documents to look at.")
    )
)]
pub async fn suggest(
    State(state): State<AppState>,
    caller: Who,
    Path(types): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let answer = suggested(&state, Purpose::Detect, caller, (&types, &body)).await?;
    Ok(render::json(&answer, pretty))
}

/// What `_suggest/{types}` answers about the detector or the forecaster in `body`.
pub(crate) async fn suggested(
    state: &AppState,
    purpose: Purpose,
    caller: Who,
    (types, body): (&str, &[u8]),
) -> Result<Value, OpenSearchError> {
    let detector = Definition::of(purpose, &parse(body)?)
        .map_err(|refusal| Refusal::bad(format!("Validation Failed: 1: {};", refusal.reason)))?;
    let types: Vec<&str> = types.split(',').collect();
    let has = |name: &str| types.contains(&name);
    let wants = Wants {
        interval: has(purpose.interval()),
        history: has("history"),
        delay: has("window_delay"),
    };
    let wants_horizon = purpose == Purpose::Forecast && has("horizon");
    if !(wants.interval || wants.history || wants.delay || wants_horizon) {
        return Err(Refusal {
            kind: "validation_exception",
            ..Refusal::bad("Validation Failed: 1: The given suggest type doesn't exist;")
        }
        .into());
    }
    let user = user(&state.node, caller)?;
    super::check::authorized(&state.node, user.as_ref(), &detector)?;
    let access = Access::to(purpose, (&state.engine, &state.node), user)?;
    let mut answer = wants.find(&access, &detector).await?;
    if wants_horizon {
        answer["horizon"] = json!(3 * detector.shingles);
    }
    Ok(answer)
}

/// What `_suggest` is asked for.
#[derive(Clone, Copy)]
struct Wants {
    interval: bool,
    history: bool,
    delay: bool,
}

impl Wants {
    async fn find(self, access: &Access, detector: &Definition) -> Result<Value, OpenSearchError> {
        let mut answer = json!({});
        let mut failures = Vec::new();
        if self.interval || self.history {
            match self.interval_and_history(access, detector).await {
                Ok((interval, history)) => {
                    if let Some(interval) = interval {
                        answer["interval"] = interval.render();
                    }
                    if let Some(history) = history {
                        answer["history"] = json!(history);
                    }
                }
                Err(failure) => failures.push(failure),
            }
        }
        if self.delay {
            match newest(access, detector, false).await {
                Ok(Some(newest)) => {
                    answer["windowDelay"] = advise::delay(detector, newest.time, now()).render();
                }
                Ok(None) => failures.push("Cannot find a good window delay.".to_owned()),
                Err(failed) => failures.push(failed.reason),
            }
        }
        if failures.is_empty() {
            return Ok(answer);
        }
        let reason = format!(
            "Fail to suggest parameters Exceptions: [{}]",
            failures.join(", ")
        );
        Err(Refusal {
            status: 500,
            kind: "runtime_exception",
            ..Refusal::bad(reason)
        }
        .into())
    }

    /// The interval that suits, and how many rows there are to learn from with it.
    async fn interval_and_history(
        self,
        access: &Access,
        detector: &Definition,
    ) -> Result<(Option<Period>, Option<usize>), String> {
        const EMPTY: &str = "Empty data. Cannot find a good interval.";
        let failed = |failed: Failed| failed.reason;
        let (minutes, entity) = if self.interval {
            let catalog = access.engine.catalog();
            let is_gone = |name: &str| catalog.resolve(name).unwrap_or_default().is_empty();
            let asked = detector.indices.join(",");
            if parts(&asked).any(|part| is_gone(part.text)) {
                return Err(EMPTY.into());
            }
            let newest = newest(access, detector, true).await.map_err(failed)?;
            let newest = newest.ok_or(EMPTY)?;
            let minutes = interval(access, detector, &newest).await.map_err(failed)?;
            (minutes, newest.entity)
        } else {
            (Some(advise::minutes_up(detector.interval.millis())), None)
        };
        let period = minutes.map(Period::minutes);
        if !self.history {
            return Ok((period, None));
        }
        let Some(minutes) = minutes else {
            return Ok((None, Some(detector.usual_history())));
        };
        let times = search::times(detector, entity.as_ref());
        let answer = access.search(detector, &times).await.map_err(failed)?;
        let times = search::found_times(&answer).ok_or("There is no data in the time field")?;
        let times = (times.0, times.1.min(now()));
        Ok((period, Some(advise::history(detector, times, minutes))))
    }
}
