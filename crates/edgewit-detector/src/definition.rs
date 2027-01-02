//! What a detector or a forecaster is: the body of a request, with the plugin's words for what it refuses.

mod check;
mod purpose;
mod size;

use edgewit_forest::{Fill, Settings};
use serde_json::{Map, Value, json};

pub use purpose::Purpose;

use crate::{
    Refusal,
    feature::Feature,
    fields::Fields,
    fill::Imputation,
    period::Period,
    rule::{self, Rule},
};

/// How many rows it takes before a detector says something.
pub const FEWEST_ROWS: usize = 32;

const RECENCY: i64 = 2560;

#[derive(Debug, Clone, PartialEq)]
pub struct Definition {
    /// What it does with the rows.
    pub purpose: Purpose,
    pub name: String,
    pub description: String,
    pub time_field: String,
    pub indices: Vec<String>,
    /// The query that chooses the documents.
    pub filter: Value,
    pub features: Vec<Feature>,
    pub interval: Period,
    /// How long documents take to arrive.
    pub delay: Period,
    /// How many rows are looked at together.
    pub shingles: usize,
    /// How many rows a forecaster looks ahead.
    pub horizon: usize,
    /// After how many rows one counts for little.
    pub recency: i64,
    /// How many rows to learn from at the start.
    pub history: usize,
    /// The fields that part the documents: each of their values is watched on its own.
    pub categories: Vec<String>,
    pub imputation: Option<Imputation>,
    pub rules: Vec<Rule>,
    /// The alias of its own results.
    pub result_index: Option<String>,
    /// Fields that are kept as they were written: what the results index is like, how often to look, and for a user
    /// interface.
    kept: Map<String, Value>,
}

/// The fields of [`Definition::kept`], and whether they need a `result_index`.
const KEPT: [(&str, bool); 9] = [
    ("ui_metadata", false),
    ("result_index_min_size", true),
    ("result_index_min_age", true),
    ("result_index_ttl", true),
    ("flatten_custom_result_index", true),
    ("suggested_seasonality", false),
    ("frequency", false),
    ("last_ui_breaking_change_time", false),
    ("auto_created", false),
];

impl Definition {
    /// The detector in `body`.
    ///
    /// # Errors
    ///
    /// Something is missing, or cannot be.
    pub fn parse(body: &Value) -> Result<Self, Refusal> {
        Self::of(Purpose::Detect, body)
    }

    /// The detector or the forecaster in `body`.
    ///
    /// # Errors
    ///
    /// Something is missing, or cannot be.
    pub fn of(purpose: Purpose, body: &Value) -> Result<Self, Refusal> {
        let fields = Fields::of(body, purpose.noun())?;
        let features = Feature::all(fields.list("feature_attributes")?)?;
        let part = purpose.interval();
        let interval = match fields.get(part) {
            Some(interval) => Period::parse(interval, part, purpose.interval_label())?,
            None => Period::minutes(10),
        };
        let delay = match fields.get("window_delay") {
            Some(delay) => Period::parse(delay, "window_delay", "Window delay interval")?,
            None => Period::seconds(0),
        };
        let imputation = fields.get("imputation_option").map(Imputation::parse);
        let name = fields.text("name")?.filter(|name| !name.trim().is_empty());
        let name = name.ok_or_else(|| Refusal::issue("name", "name should be set"))?;
        let time_field = fields.text("time_field")?;
        let time_field = time_field.filter(|field| !field.trim().is_empty());
        let horizon = size::horizon(purpose, &fields)?;
        let shingles = size::shingles(purpose, &fields, horizon)?;
        let definition = Self {
            purpose,
            name,
            description: fields.text("description")?.unwrap_or_default(),
            time_field: time_field
                .ok_or_else(|| Refusal::issue("time_field", "Time field should be set"))?,
            indices: fields.texts("indices")?.unwrap_or_default(),
            filter: filter(fields.get("filter_query")),
            interval,
            delay,
            shingles,
            horizon: horizon.unwrap_or(3 * shingles),
            recency: fields.whole("recency_emphasis")?.unwrap_or(RECENCY),
            history: size::history(&fields, shingles)?,
            categories: fields.texts("category_field")?.unwrap_or_default(),
            imputation: imputation.transpose()?,
            rules: Vec::new(),
            features,
            result_index: fields
                .text("result_index")?
                .filter(|index| !index.trim().is_empty()),
            kept: Map::new(),
        };
        definition.check(&fields)?;
        let rules = match purpose {
            Purpose::Detect => Rule::all(fields.list("rules")?, &definition.features)?,
            Purpose::Forecast => Vec::new(),
        };
        let kept = KEPT
            .iter()
            .filter(|(_, needs_index)| !needs_index || definition.result_index.is_some());
        let kept =
            kept.filter_map(|(name, _)| Some(((*name).to_owned(), fields.get(name)?.clone())));
        Ok(Self {
            kept: kept.collect(),
            rules,
            ..definition
        })
    }

    /// How many rows it learns from when nothing is said.
    #[must_use]
    pub const fn usual_history(&self) -> usize {
        FEWEST_ROWS + self.shingles
    }

    /// The features that count.
    #[must_use]
    pub fn enabled(&self) -> Vec<&Feature> {
        self.features
            .iter()
            .filter(|feature| feature.enabled)
            .collect()
    }

    /// How often it looks: every interval, or as its `frequency` says.
    #[must_use]
    pub fn every(&self) -> i64 {
        let frequency = self.kept.get("frequency");
        let frequency =
            frequency.and_then(|value| Period::parse(value, "frequency", "Frequency").ok());
        frequency.unwrap_or(self.interval).millis()
    }

    /// The number of days in the field `name`, about the indices of its own results.
    #[must_use]
    pub fn days(&self, name: &str) -> Option<i64> {
        self.kept.get(name).and_then(Value::as_i64)
    }

    /// What its forests are made with, of which each starts from a `seed` of its own.
    #[must_use]
    pub fn settings(&self, seed: i64) -> Settings {
        let features = self.enabled();
        let fill = self.imputation.as_ref();
        Settings {
            width: features.len(),
            rows: self.shingles,
            decay: 1.0 / f64::from(i32::try_from(self.recency).unwrap_or(i32::MAX)),
            fill: fill.map_or(Fill::Previous, |fill| fill.fill(&features)),
            ignored: rule::ignored(&self.rules, &features),
            seed,
            ..Settings::new(features.len(), self.shingles)
        }
    }

    /// Marks that it is for something else since `at`, for the user interface.
    pub fn broke(&mut self, at: i64) {
        self.kept
            .insert("last_ui_breaking_change_time".into(), json!(at));
    }

    /// Gives an id of `ids` to each feature that has none.
    pub fn name_features(&mut self, mut ids: impl FnMut() -> String) {
        for feature in &mut self.features {
            feature.id.get_or_insert_with(&mut ids);
        }
    }

    /// The detector as the API shows it, changed last at `updated`, in milliseconds since 1970.
    #[must_use]
    pub fn render(&self, updated: i64) -> Value {
        let mut shown = json!({
            "name": self.name,
            "description": self.description,
            "filter_query": self.filter,
            "window_delay": self.delay.render(),
            "shingle_size": self.shingles,
            "schema_version": 0,
            "feature_attributes": self.features.iter().map(Feature::render).collect::<Vec<_>>(),
            "recency_emphasis": self.recency,
            "history": self.history,
            "time_field": self.time_field,
            "indices": self.indices,
            "last_update_time": updated,
            (self.purpose.interval()): self.interval.render(),
        });
        match self.purpose {
            Purpose::Detect => {
                shown["detector_type"] = json!(self.kind());
                shown["rules"] = self.rules.iter().map(Rule::render).collect();
            }
            Purpose::Forecast => {
                shown["horizon"] = json!(self.horizon);
                if self.result_index.is_some() {
                    shown["flatten_custom_result_index"] = json!(false);
                }
            }
        }
        if !self.categories.is_empty() {
            shown["category_field"] = json!(self.categories);
        }
        if let Some(index) = &self.result_index {
            shown["result_index"] = json!(index);
        }
        if let Some(imputation) = &self.imputation {
            shown["imputation_option"] = imputation.render();
        }
        for (name, value) in &self.kept {
            shown[name] = value.clone();
        }
        shown
    }

    /// Whether each value of its categories is watched on its own.
    #[must_use]
    pub const fn is_parted(&self) -> bool {
        !self.categories.is_empty()
    }

    #[must_use]
    pub const fn kind(&self) -> &'static str {
        if self.is_parted() {
            "MULTI_ENTITY"
        } else {
            "SINGLE_ENTITY"
        }
    }

    /// Whether models of `self` are no good for `new`: they learnt something else.
    #[must_use]
    pub fn is_other_stream(&self, new: &Self) -> bool {
        let streams = |detector: &Self| {
            let features = detector.enabled().into_iter();
            let features: Vec<_> = features
                .map(|feature| feature.aggregation.clone())
                .collect();
            (
                (features, detector.filter.clone(), detector.indices.clone()),
                (
                    detector.time_field.clone(),
                    detector.interval,
                    detector.shingles,
                ),
                (
                    detector.recency,
                    detector.categories.clone(),
                    detector.imputation.clone(),
                    detector.horizon,
                ),
            )
        };
        streams(self) != streams(new)
    }
}

fn filter(query: Option<&Value>) -> Value {
    let all = || json!({"match_all": {"boost": 1.0}});
    let is_plain = |query: &Value| {
        let plain = query["match_all"].as_object();
        query.as_object().is_some_and(Map::is_empty) || plain.is_some_and(Map::is_empty)
    };
    query
        .filter(|query| !is_plain(query))
        .cloned()
        .unwrap_or_else(all)
}

#[cfg(test)]
mod tests;
