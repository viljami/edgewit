//! What looking at documents as they come in and looking at old ones have in common: the rows of a stream, and what is
//! written about them.

use edgewit_core::search::now;
use edgewit_detector::{
    definition::Definition,
    entity::Entity,
    learner::Learner,
    model::model_id,
    result::{Of, no_data},
    row::{self, Row},
    search,
};
use serde_json::Value;

use super::access::Access;
use crate::{indices::blocking, internal::Failed};

/// How many documents are made before they are written, about.
const PIECE: usize = 5000;

/// The results of some rows, with their ids.
pub(super) type Results = Vec<(String, Value)>;

/// Whose rows they are.
#[derive(Clone, Copy)]
pub(super) struct Whose<'a> {
    /// The detector or the forecaster.
    pub id: &'a str,
    pub entity: Option<&'a Entity>,
    pub task: Option<&'a str>,
}

/// Gives `learner` the `rows` of a forecaster piece by piece, and writes what it says. The learner, and whether it said
/// what it expects of the next rows.
pub(super) async fn learn(
    access: &Access,
    forecaster: &Definition,
    whose: Whose<'_>,
    (mut learner, rows): (Learner, Vec<Row>),
) -> Result<(Learner, bool), Failed> {
    let mut has_forecasts = false;
    for piece in rows.chunks((PIECE / forecaster.horizon.max(1)).max(1)) {
        let (piece, detector) = (piece.to_vec(), forecaster.clone());
        let (id, entity) = (whose.id.to_owned(), whose.entity.cloned());
        let task = whose.task.map(str::to_owned);
        let judged = blocking(move || {
            let model = model_id(&id, entity.as_ref());
            let of = Of {
                detector: &detector,
                id: Some(&id),
                entity: entity.as_ref(),
                model: Some(&model),
                task: task.as_deref(),
            };
            let mut results = Results::new();
            judge(&of, &mut learner, &piece, false, &mut results);
            Ok((learner, results))
        });
        let (next, results) = judged
            .await
            .map_err(|err| Failed::without_answer(err.reason()))?;
        learner = next;
        has_forecasts |= results
            .iter()
            .any(|(_, result)| result.get("forecast_value").is_some());
        access.write(forecaster, results).await?;
    }
    Ok((learner, has_forecasts))
}

/// Gives `model` the `rows` and puts the results to `results`. With `with_missing`, rows without documents have one too.
pub(super) fn judge(
    of: &Of,
    model: &mut Learner,
    rows: &[Row],
    with_missing: bool,
    results: &mut Results,
) {
    // Looking at the same rows again writes the same documents.
    let whose: Vec<&str> = of.task.into_iter().chain(of.model).collect();
    let whose = whose.join(":");
    for row in rows {
        let at = now();
        let mut said = model.take(of, row, at);
        if said.is_empty() && with_missing {
            let id = of.id.unwrap_or_default();
            let error = no_data(of.detector.purpose, id, (row.start, row.end));
            said.push(of.error(row, &error, at));
        }
        for (number, result) in said.into_iter().enumerate() {
            let id = match number {
                0 => format!("{whose}:{}", row.end),
                ahead => format!("{whose}:{}:{ahead}", row.end),
            };
            results.push((id, result));
        }
    }
}

/// What an interval without documents says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Empty {
    /// Nothing.
    Missing,
    /// What the aggregations say about no documents, once there have been some: a sum is 0.
    Counted,
}

/// The rows of `entity` from `start` to before `end`, in as many searches as it takes.
pub(super) async fn rows(
    access: &Access,
    detector: &Definition,
    entity: Option<&Entity>,
    (start, end): (i64, i64),
    empty: Empty,
) -> Result<Vec<Row>, Failed> {
    let mut counted = (empty == Empty::Missing).then_some(i64::MAX);
    let piece = search::MOST_ROWS * detector.interval.millis();
    let mut rows = Vec::new();
    let mut at = start;
    while at < end {
        let to = end.min(at + piece);
        let answer = access
            .search(detector, &search::rows(detector, entity, (at, to)))
            .await?;
        let from = match counted {
            Some(from) => from,
            None if row::begins_empty(&answer) => {
                let asked = search::times(detector, entity);
                let times = access.search(detector, &asked).await?;
                search::found_times(&times).map_or(i64::MAX, |(oldest, _)| oldest)
            }
            None => at,
        };
        counted = Some(from);
        rows.extend(row::rows(detector, &answer, (at, to), from));
        at = to;
    }
    Ok(rows)
}
