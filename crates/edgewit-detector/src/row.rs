//! What a detector sees of one interval: a number for each of its features.

use serde_json::Value;

use crate::{definition::Definition, entity::Entity};

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// The interval, in milliseconds since 1970, without its end.
    pub start: i64,
    pub end: i64,
    /// Of the enabled features, `NaN` where there is none. Empty when there was no document at all.
    pub values: Vec<f64>,
}

impl Row {
    /// Whether every feature has a value.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        !self.values.is_empty() && self.values.iter().all(|value| value.is_finite())
    }
}

/// The rows from `start` to before `end`, of an answer to [`crate::search::rows`].
#[must_use]
pub fn rows(detector: &Definition, answer: &Value, (start, end): (i64, i64)) -> Vec<Row> {
    let every = detector.interval.millis();
    let mut buckets = answer["aggregations"]["rows"]["buckets"]
        .as_array()
        .into_iter()
        .flatten()
        .peekable();
    let mut rows = Vec::new();
    let mut at = start;
    while at + every <= end {
        while buckets
            .next_if(|bucket| bucket["key"].as_i64() < Some(at))
            .is_some()
        {}
        let bucket = buckets.next_if(|bucket| bucket["key"] == at);
        rows.push(Row {
            start: at,
            end: at + every,
            values: bucket
                .map(|bucket| values(detector, bucket))
                .unwrap_or_default(),
        });
        at += every;
    }
    rows
}

/// The entities in an answer to [`crate::search::entities`], with their row of that interval, and the key to go on
/// after.
#[must_use]
pub fn entities(
    detector: &Definition,
    answer: &Value,
    (start, end): (i64, i64),
) -> (Vec<(Entity, Row)>, Option<Value>) {
    let found = &answer["aggregations"]["entities"];
    let buckets = found["buckets"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|bucket| {
            let row = Row {
                start,
                end,
                values: values(detector, bucket),
            };
            (Entity::of_key(&detector.categories, &bucket["key"]), row)
        });
    (buckets.collect(), found.get("after_key").cloned())
}

/// The values of the features in `bucket`; none when it has no document.
fn values(detector: &Definition, bucket: &Value) -> Vec<f64> {
    if bucket["doc_count"] == 0 {
        return Vec::new();
    }
    let features = detector.enabled().into_iter();
    let id = |feature: &crate::feature::Feature| feature.id.clone().unwrap_or_default();
    features
        .map(|feature| number(&bucket[id(feature)]).unwrap_or(f64::NAN))
        .collect()
}

/// The number of an aggregation: its value, its first percentile, or that of the aggregation inside it.
#[must_use]
pub fn number(aggregation: &Value) -> Option<f64> {
    if let Some(value) = aggregation.get("value") {
        return value.as_f64();
    }
    if let Some(values) = aggregation["values"].as_object() {
        return values.values().find_map(Value::as_f64);
    }
    aggregation
        .as_object()?
        .values()
        .filter(|inner| inner.is_object())
        .find_map(number)
}

#[cfg(test)]
mod tests;
