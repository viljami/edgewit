//! What a forecaster learns and says: for each row what came, and what it expects of the next ones.

use edgewit_core::{murmur::murmur3, search::sort::score_value};
use edgewit_forest::{Cast, Caster};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    definition::{Definition, FEWEST_ROWS},
    fill::Filled,
    model::{from_text, model_id, to_text},
    result::{Of, date},
    row::Row,
};

/// The version of [`mappings`].
const SCHEMA: u32 = 1;

/// The bytes of one number that is foreseen, with its range. Each of the last forecasts, as many as rows ahead, has one for
/// each row ahead.
const NUMBER: usize = 12;
/// The bytes that it takes to know how wrong the forecasts of one row ahead were.
const WRONG: usize = 132;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Foreseer {
    caster: Caster,
    /// The end of the last row, whether there was something in it or not; 0 before the first.
    pub until: i64,
    /// The last values, for those that are missing.
    last: Vec<f64>,
    /// How many rows it takes before it says something.
    fewest: usize,
}

/// What became of a row.
#[derive(Debug, Clone, PartialEq)]
pub struct Foreseen {
    /// With others for those that are missing.
    pub values: Vec<f64>,
    pub cast: Cast,
}

impl Foreseer {
    /// One that knows nothing, whose [`model_id`] is `id`.
    #[must_use]
    pub fn new(forecaster: &Definition, id: &str) -> Self {
        let settings = forecaster.settings(murmur3(id.as_bytes()).0.cast_signed());
        Self {
            last: vec![0.0; settings.width],
            caster: Caster::new(settings, forecaster.horizon),
            until: 0,
            fewest: FEWEST_ROWS.max(forecaster.shingles),
        }
    }

    /// Takes the next row. `None` when nothing can be said of it: too much is missing.
    pub fn take(&mut self, forecaster: &Definition, row: &Row) -> Option<Foreseen> {
        self.until = row.end;
        let filled = Filled::of(forecaster, row, &self.last)?;
        self.last.clone_from(&filled.values);
        Some(Foreseen {
            cast: self.caster.next(row.end / 1000, &filled.values),
            values: filled.values,
        })
    }

    /// Takes less memory until the next row.
    pub fn rest(&mut self) {
        self.caster.rest();
    }

    /// How many rows it still needs before it says something of the next.
    #[must_use]
    pub const fn needs(&self) -> u64 {
        (self.fewest as u64).saturating_sub(self.caster.seen())
    }

    /// It as a text, to keep it.
    ///
    /// # Errors
    ///
    /// It cannot be written.
    pub fn write(&self) -> Result<String, String> {
        to_text(self)
    }

    /// The one that [`Foreseer::write`] wrote.
    ///
    /// # Errors
    ///
    /// It is something else.
    pub fn read(text: &str) -> Result<Self, String> {
        from_text(text)
    }
}

/// About how many bytes a model of `forecaster` takes more than one of a detector.
pub(crate) const fn bytes(forecaster: &Definition) -> usize {
    (WRONG + NUMBER * forecaster.horizon) * forecaster.horizon
}

impl Of<'_> {
    /// The documents of `row`, from what was foreseen of it at `now`: what came, and for each of the next rows what to
    /// expect.
    #[must_use]
    pub fn forecasts(&self, row: &Row, foreseen: &Foreseen, now: i64) -> Vec<Value> {
        let mut about = self.about(row, now);
        about.insert(
            "data_quality".into(),
            json!(foreseen.cast.confidence.min(1.0)),
        );
        let mut documents = Vec::new();
        // A forecaster has one.
        let Some(feature) = self.detector.enabled().into_iter().next() else {
            return documents;
        };
        let mut came = about.clone();
        let data = foreseen.values.iter().map(
            |value| json!({"feature_id": feature.id, "feature_name": feature.name, "data": value}),
        );
        came.insert("feature_data".into(), data.collect());
        documents.push(Value::Object(came));
        let Some(ranges) = &foreseen.cast.ranges else {
            return documents;
        };
        let every = self.detector.interval.millis();
        let bounds = ranges.lower.iter().zip(&ranges.upper);
        let mut start = row.end;
        for (ahead, (value, (lower, upper))) in (1..).zip(ranges.values.iter().zip(bounds)) {
            let mut document = about.clone();
            let mut put = |name: &str, value: Value| document.insert(name.to_owned(), value);
            put("feature_id", json!(feature.id));
            put("forecast_value", score_value(*value));
            put("forecast_lower_bound", score_value(*lower));
            put("forecast_upper_bound", score_value(*upper));
            put("confidence_interval_width", score_value(upper - lower));
            put("forecast_data_start_time", json!(start));
            put("forecast_data_end_time", json!(start + every));
            put("horizon_index", json!(ahead));
            documents.push(Value::Object(document));
            start += every;
        }
        documents
    }

    /// The document of a `row` of a forecaster that nothing can be said of, because of `error`.
    pub(crate) fn no_forecast(&self, row: &Row, error: &str, now: i64) -> Value {
        let mut document = self.about(row, now);
        document.insert("feature_data".into(), json!([]));
        document.insert("error".into(), json!(error));
        Value::Object(document)
    }

    fn about(&self, row: &Row, now: i64) -> Map<String, Value> {
        let mut document = Map::new();
        let mut put = |name: &str, value: Value| document.insert(name.to_owned(), value);
        put("forecaster_id", json!(self.id));
        put("schema_version", json!(SCHEMA));
        put("data_start_time", json!(row.start));
        put("data_end_time", json!(row.end));
        put("execution_start_time", json!(now));
        put("execution_end_time", json!(now));
        if let Some(entity) = self.entity {
            put("entity", entity.render());
            put(
                "entity_id",
                json!(self.id.map(|id| model_id(id, self.entity))),
            );
        }
        if let Some(task) = self.task {
            put("task_id", json!(task));
        }
        document
    }
}

/// The mappings of an index of forecasts.
#[must_use]
pub fn mappings() -> Value {
    let (date, keyword, number) = (
        date(),
        json!({"type": "keyword"}),
        json!({"type": "double"}),
    );
    let words = json!({"type": "text", "fields": {"keyword": {"type": "keyword"}}});
    json!({
        "dynamic": "false",
        "_meta": {"schema_version": SCHEMA},
        "properties": {
            "confidence_interval_width": number,
            "data_end_time": date,
            "data_quality": number,
            "data_start_time": date,
            "entity": {"type": "nested", "properties": {"name": keyword, "value": keyword}},
            "entity_id": keyword,
            "error": {"type": "text"},
            "execution_end_time": date,
            "execution_start_time": date,
            "feature_data": {"type": "nested", "properties": {
                "data": number, "feature_id": keyword, "feature_name": keyword
            }},
            "feature_id": keyword,
            "forecast_data_end_time": date,
            "forecast_data_start_time": date,
            "forecast_lower_bound": number,
            "forecast_upper_bound": number,
            "forecast_value": number,
            "forecaster_id": keyword,
            "horizon_index": {"type": "integer"},
            "model_id": keyword,
            "schema_version": {"type": "integer"},
            "task_id": keyword,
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
