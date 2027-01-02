//! The documents that a detector writes: what it said of each interval.

use edgewit_forest::Anomaly;
use serde_json::{Map, Value, json};

use crate::{
    definition::{Definition, Purpose},
    entity::Entity,
    model::Judged,
    row::Row,
    rule::{Kind, Rule},
};

/// The version of [`mappings`].
const SCHEMA: u32 = 7;

/// What an interval from `start` to before `end` says that has no document, of the detector `id`.
#[must_use]
pub fn no_data(purpose: Purpose, id: &str, (start, end): (i64, i64)) -> String {
    match purpose {
        Purpose::Detect => "No data in current detection window".to_owned(),
        Purpose::Forecast => format!("{NO_DATA} {start} and {end} for {id}"),
    }
}

/// How that begins for a forecaster.
pub const NO_DATA: &str = "No data in current window between";

/// Whose results they are.
#[derive(Debug, Clone, Copy)]
pub struct Of<'a> {
    pub detector: &'a Definition,
    /// The id of the detector; `None` for one that is not stored.
    pub id: Option<&'a str>,
    pub entity: Option<&'a Entity>,
    /// The model that watches as documents come in.
    pub model: Option<&'a str>,
    /// The task that looks at old documents.
    pub task: Option<&'a str>,
}

impl Of<'_> {
    /// The document of `row`, from what became of it, at `now`.
    #[must_use]
    pub fn result(&self, row: &Row, judged: &Judged, now: i64) -> Value {
        let mut document = self.start(row, now);
        let said = &judged.said;
        document.insert("feature_data".into(), self.data(row, judged));
        document.insert("anomaly_score".into(), json!(said.score));
        document.insert("anomaly_grade".into(), json!(0.0));
        document.insert("confidence".into(), json!(said.confidence.min(1.0)));
        document.insert("threshold".into(), json!(said.threshold));
        if let Some(anomaly) = &said.anomaly {
            self.add_anomaly(&mut document, row, anomaly);
        }
        if let Some((_, is_missing)) = &judged.filled {
            let features = self.detector.enabled().into_iter().zip(is_missing);
            let imputed = features
                .map(|(feature, missing)| json!({"feature_id": feature.id, "imputed": missing}));
            document.insert("feature_imputed".into(), imputed.collect());
        }
        Value::Object(document)
    }

    /// The result of `row` in a preview, which also shows rows from before the model was ready.
    #[must_use]
    pub fn preview(&self, row: &Row, judged: &Judged) -> Value {
        let mut shown = self.result(row, judged, 0);
        if let Some(fields) = shown.as_object_mut() {
            fields.remove("execution_start_time");
            fields.remove("execution_end_time");
            fields.insert("schema_version".into(), json!(0));
            if judged.said.score <= 0.0 {
                fields.insert("confidence".into(), json!(0.0));
            }
        }
        shown
    }

    /// The document of a `row` that nothing can be said of, because of `error`.
    #[must_use]
    pub fn error(&self, row: &Row, error: &str, now: i64) -> Value {
        if self.detector.purpose == Purpose::Forecast {
            return self.no_forecast(row, error, now);
        }
        let mut document = self.start(row, now);
        document.insert("error".into(), json!(error));
        Value::Object(document)
    }

    fn start(&self, row: &Row, now: i64) -> Map<String, Value> {
        let mut document = Map::new();
        let mut put = |name: &str, value: Value| document.insert(name.to_owned(), value);
        put("detector_id", json!(self.id));
        put("schema_version", json!(SCHEMA));
        put("data_start_time", json!(row.start));
        put("data_end_time", json!(row.end));
        put("execution_start_time", json!(now));
        put("execution_end_time", json!(now));
        if let Some(entity) = self.entity {
            put("entity", entity.render());
        }
        if let Some(model) = self.model {
            put("model_id", json!(model));
        }
        if let Some(task) = self.task {
            put("task_id", json!(task));
        }
        document
    }

    fn data(&self, row: &Row, judged: &Judged) -> Value {
        let rounded = |value: &f64| (value * 1000.0).round() / 1000.0;
        let values: Vec<f64> = match &judged.filled {
            Some((filled, _)) => filled.iter().map(rounded).collect(),
            None => row.values.clone(),
        };
        let features = self.detector.enabled().into_iter().zip(values);
        let data = features.map(|(feature, value)| {
            json!({"feature_id": feature.id, "feature_name": feature.name, "data": value})
        });
        data.collect()
    }

    /// A value for each feature.
    fn by_feature(&self, values: &[f64]) -> Value {
        let features = self.detector.enabled().into_iter().zip(values);
        let values =
            features.map(|(feature, value)| json!({"feature_id": feature.id, "data": value}));
        values.collect()
    }

    fn add_anomaly(&self, document: &mut Map<String, Value>, row: &Row, anomaly: &Anomaly) {
        let mut put = |name: &str, value: Value| document.insert(name.to_owned(), value);
        let grade = if self.is_minded(anomaly) {
            anomaly.grade
        } else {
            0.0
        };
        put("anomaly_grade", json!(grade));
        put("relevant_attribution", self.by_feature(&anomaly.parts));
        if anomaly.back > 0 {
            let back = i64::try_from(anomaly.back).unwrap_or_default();
            let start = row.start - back * self.detector.interval.millis();
            put("approx_anomaly_start_time", json!(start));
            put("past_values", self.by_feature(&anomaly.values));
        }
        if let Some(expected) = &anomaly.expected {
            let list = self.by_feature(expected);
            put(
                "expected_values",
                json!([{"likelihood": 1.0, "value_list": list}]),
            );
        }
    }

    /// Whether `anomaly` is not on a side that a rule ignores, for the features that had most to do with it.
    fn is_minded(&self, anomaly: &Anomaly) -> bool {
        let rounded = |part: f64| (part * 100.0).round();
        let most = anomaly
            .parts
            .iter()
            .map(|part| rounded(*part))
            .fold(f64::MIN, f64::max);
        let features = self.detector.enabled();
        let conditions = |rule: &'_ Rule| rule.conditions.clone();
        let mut conditions = self.detector.rules.iter().flat_map(conditions);
        !conditions.any(|condition| {
            let named = features
                .iter()
                .position(|feature| feature.name == condition.feature);
            named.is_some_and(|at| {
                let expected = anomaly
                    .expected
                    .as_ref()
                    .map_or(0.0, |expected| expected[at]);
                let value = anomaly.values[at];
                rounded(anomaly.parts[at]) >= most
                    && match condition.kind {
                        Kind::Above => value > expected,
                        Kind::Below => value < expected,
                        _ => false,
                    }
            })
        })
    }
}

pub(crate) fn date() -> Value {
    json!({"type": "date", "format": "strict_date_time||epoch_millis"})
}

/// The mappings of an index of results.
#[must_use]
pub fn mappings() -> Value {
    let date = date();
    let of_feature = json!({"data": {"type": "double"}, "feature_id": {"type": "keyword"}});
    let of_features = json!({"type": "nested", "properties": of_feature});
    let words = json!({"type": "text", "fields": {"keyword": {"type": "keyword"}}});
    json!({
        "dynamic": "false",
        "_meta": {"schema_version": SCHEMA},
        "properties": {
            "anomaly_grade": {"type": "double"},
            "anomaly_score": {"type": "double"},
            "approx_anomaly_start_time": date,
            "confidence": {"type": "double"},
            "data_end_time": date,
            "data_start_time": date,
            "detector_id": {"type": "keyword"},
            "entity": {"type": "nested", "properties": {
                "name": {"type": "keyword"}, "value": {"type": "keyword"}
            }},
            "error": {"type": "text"},
            "execution_end_time": date,
            "execution_start_time": date,
            "expected_values": {"type": "nested", "properties": {
                "likelihood": {"type": "double"}, "value_list": of_features
            }},
            "feature_data": {"type": "nested", "properties": {
                "data": {"type": "double"},
                "feature_id": {"type": "keyword"},
                "feature_name": {"type": "keyword"}
            }},
            "feature_imputed": {"type": "nested", "properties": {
                "feature_id": {"type": "keyword"}, "imputed": {"type": "boolean"}
            }},
            "is_anomaly": {"type": "boolean"},
            "model_id": {"type": "keyword"},
            "past_values": of_features,
            "relevant_attribution": of_features,
            "schema_version": {"type": "integer"},
            "task_id": {"type": "keyword"},
            "threshold": {"type": "double"},
            "user": {"type": "nested", "properties": {
                "backend_roles": words,
                "custom_attribute_names": words,
                "name": {"type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}}},
                "roles": words
            }}
        }
    })
}

#[cfg(test)]
mod tests;
