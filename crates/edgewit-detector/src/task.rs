//! How far a detector is: with the documents that come in, or with the old ones that it was asked to look at.

use num_traits::AsPrimitive as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::definition::Purpose;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum State {
    Created,
    /// It still learns.
    Init,
    Running,
    Failed,
    Stopped,
    Finished,
    /// A forecaster is tried once.
    InitTest,
    TestComplete,
    InitTestFailed,
    /// A forecaster that is on has too few documents, or none just now, or its last look failed.
    AwaitingDataToInit,
    AwaitingDataToRestart,
    ForecastFailure,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    /// Such as `REALTIME_SINGLE_ENTITY`.
    pub kind: String,
    pub state: State,
    /// How much is done, and how much of what it takes to say something, from 0 to 1.
    pub progress: f64,
    pub init: f64,
    pub started: i64,
    pub ended: Option<i64>,
    pub updated: i64,
    pub error: Option<String>,
    /// The old documents to look at.
    pub range: Option<(i64, i64)>,
    /// The end of the last rows that are done.
    pub piece: Option<i64>,
    pub node: Option<String>,
    /// The detector as it was at the start.
    pub detector: Value,
}

impl Task {
    /// A new one that tries a `forecaster` once.
    #[must_use]
    pub fn trial(id: String, forecaster: Value, now: i64) -> Self {
        Self {
            state: State::InitTest,
            kind: kind("RUN_ONCE", &forecaster),
            ..Self::new(id, forecaster, None, now)
        }
    }

    /// Whether it is of a detector or of a forecaster.
    #[must_use]
    pub fn purpose(&self) -> Purpose {
        Purpose::of(&self.detector)
    }

    /// A new one, for the documents of `range` or for those that come in.
    #[must_use]
    pub fn new(id: String, detector: Value, range: Option<(i64, i64)>, now: i64) -> Self {
        let when = if range.is_some() {
            "HISTORICAL"
        } else {
            "REALTIME"
        };
        Self {
            id,
            kind: kind(when, &detector),
            state: State::Created,
            progress: 0.0,
            init: 0.0,
            started: now,
            ended: None,
            updated: now,
            error: None,
            range,
            piece: None,
            node: None,
            detector,
        }
    }

    /// Whether it goes on.
    #[must_use]
    pub const fn is_on(&self) -> bool {
        !matches!(
            self.state,
            State::Failed
                | State::Stopped
                | State::Finished
                | State::TestComplete
                | State::InitTestFailed
        )
    }

    /// Ends it as `state`, because of `error` when it failed.
    pub fn end(&mut self, state: State, error: Option<String>, now: i64) {
        self.state = state;
        self.error = error;
        self.updated = now;
        // As in OpenSearch, a trial does not say when it ended.
        if !self.kind.starts_with("RUN_ONCE") {
            self.ended = Some(now);
        }
        if state == State::Finished {
            self.progress = 1.0;
            self.init = 1.0;
        }
    }

    /// The task of the detector `id` as the API shows it.
    #[must_use]
    pub fn render(&self, id: &str) -> Value {
        let mut shown = json!({
            "task_id": self.id,
            "last_update_time": self.updated,
            "state": self.state,
            "execution_start_time": self.started,
            "is_latest": true,
            "task_type": self.kind,
        });
        let purpose = self.purpose();
        shown[purpose.noun()] = self.detector.clone();
        shown[format!("{}_id", purpose.noun())] = json!(id);
        // A trial does not say how far it is.
        if purpose == Purpose::Detect || self.kind.starts_with("REALTIME") {
            shown["task_progress"] = json!(self.progress);
            shown["init_progress"] = json!(self.init);
        }
        let mut put = |name: &str, value: Option<Value>| {
            if let Some(value) = value {
                shown[name] = value;
            }
        };
        put("error", self.error.as_ref().map(|error| json!(error)));
        put("current_piece", self.piece.map(|piece| json!(piece)));
        put("execution_end_time", self.ended.map(|ended| json!(ended)));
        put(
            "coordinating_node",
            self.node.as_ref().map(|node| json!(node)),
        );
        let range = self.range;
        let range = range.map(|(start, end)| json!({"start_time": start, "end_time": end}));
        put("detection_date_range", range);
        shown
    }
}

/// The type of a task that looks at documents `when`, for `detector`.
fn kind(when: &str, detector: &Value) -> String {
    let what = match Purpose::of(detector) {
        Purpose::Detect if detector["detector_type"] == "MULTI_ENTITY" => "HC_DETECTOR",
        Purpose::Detect => "SINGLE_ENTITY",
        Purpose::Forecast if detector["category_field"][0].is_string() => "FORECAST_HC_FORECASTER",
        Purpose::Forecast => "FORECAST_SINGLE_STREAM",
    };
    format!("{when}_{what}")
}

/// How much is done of all entities, when `at` are done and `done` of `whole` of the next one.
#[must_use]
pub fn progress((at, all): (usize, usize), (done, whole): (i64, i64)) -> f64 {
    let (done, whole): (f64, f64) = (done.as_(), whole.as_());
    let (at, all): (f64, f64) = (at.as_(), all.as_());
    (at + done / whole) / all
}

#[cfg(test)]
mod tests;
