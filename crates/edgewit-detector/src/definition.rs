//! What a detector is: the body of a request, with the plugin's words for what it refuses.

use edgewit_forest::{Fill, Settings};
use serde_json::{Map, Value, json};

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

/// What the indices of results that a detector names have to start with.
pub const RESULT_PREFIX: &str = "opensearch-ad-plugin-result-";

/// The most rows that are looked at together, and the most to learn from at the start.
const MOST_SHINGLES: i64 = 128;
const MOST_HISTORY: i64 = 10_000;

const SHINGLES: i64 = 8;
const RECENCY: i64 = 2560;

const MOST_NAME: usize = 64;
const MOST_DESCRIPTION: usize = 1000;
const MOST_RESULT_INDEX: usize = 255;
const MOST_CATEGORIES: usize = 2;
const MOST_FREQUENCY: i64 = 10_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Definition {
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
const KEPT: [(&str, bool); 8] = [
    ("ui_metadata", false),
    ("result_index_min_size", true),
    ("result_index_min_age", true),
    ("result_index_ttl", true),
    ("flatten_custom_result_index", true),
    ("suggested_seasonality", false),
    ("frequency", false),
    ("last_breaking_ui_change_time", false),
];

impl Definition {
    /// The detector in `body`.
    ///
    /// # Errors
    ///
    /// Something is missing, or cannot be.
    pub fn parse(body: &Value) -> Result<Self, Refusal> {
        let fields = Fields::of(body, "detector")?;
        let features = Feature::all(fields.list("feature_attributes")?)?;
        let interval = match fields.get("detection_interval") {
            Some(interval) => Period::parse(interval, "detection_interval", "Detection interval")?,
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
        let shingles = shingles(&fields)?;
        let definition = Self {
            name,
            description: fields.text("description")?.unwrap_or_default(),
            time_field: time_field
                .ok_or_else(|| Refusal::issue("time_field", "Time field should be set"))?,
            indices: fields.texts("indices")?.unwrap_or_default(),
            filter: filter(fields.get("filter_query")),
            interval,
            delay,
            shingles,
            recency: fields.whole("recency_emphasis")?.unwrap_or(RECENCY),
            history: history(&fields, shingles)?,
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
        let rules = Rule::all(fields.list("rules")?, &definition.features)?;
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

    fn check(&self, fields: &Fields) -> Result<(), Refusal> {
        if self.indices.is_empty() {
            return Err(Refusal::issue("indices", "Indices should be set"));
        }
        let source = fields
            .text("source_type")?
            .unwrap_or_default()
            .to_uppercase();
        if source == "PPL" || fields.get("ppl_source").is_some() {
            let reason = "Edgewit does not support detectors with the source_type PPL";
            return Err(Refusal::issue("general_settings", reason));
        }
        if self
            .features
            .iter()
            .any(|feature| feature.aggregation.is_empty())
        {
            let reason =
                "feature_attributes.aggregation_query must be set when source_type is OPENSEARCH.";
            return Err(Refusal::issue("feature_attributes", reason));
        }
        if let Some(index) = &self.result_index {
            check_result_index(index)?;
        }
        if fields.flag("flatten_custom_result_index")? == Some(true) {
            let reason = "Edgewit does not support flatten_custom_result_index";
            return Err(Refusal::issue("result_index", reason));
        }
        if self.recency <= 1 {
            let reason = "Recency emphasis must be an integer greater than 1.";
            return Err(Refusal::issue("recency_emphasis", reason));
        }
        if self.description.chars().count() > MOST_DESCRIPTION {
            let reason = format!(
                "Description length is too long. Max length is {MOST_DESCRIPTION} characters."
            );
            return Err(Refusal::issue("description", reason));
        }
        Feature::check(&self.features)?;
        if let Some(imputation) = &self.imputation {
            imputation.check(&self.enabled())?;
        }
        if self.interval.interval == 0 {
            let reason = "Detection interval must be a positive integer";
            return Err(Refusal::issue("detection_interval", reason));
        }
        if let Some(frequency) = fields.get("frequency") {
            self.check_frequency(Period::parse(frequency, "frequency", "Frequency")?)?;
        }
        if self.categories.len() > MOST_CATEGORIES {
            let reason = format!(
                "Currently we only support up to {MOST_CATEGORIES} categorical field/s in order to bound system \
                 resource consumption."
            );
            return Err(Refusal::issue("category_field", reason));
        }
        self.check_name()
    }

    fn check_name(&self) -> Result<(), Refusal> {
        let is_known = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
        if !self.name.chars().all(is_known) {
            let reason = "Valid characters for name are a-z, A-Z, 0-9, -(hyphen), _(underscore) and .(period)";
            return Err(Refusal::issue("name", reason));
        }
        if self.name.len() > MOST_NAME {
            let reason =
                format!("Name should be shortened. The maximum limit is {MOST_NAME} characters.");
            return Err(Refusal::issue("name", reason));
        }
        Ok(())
    }

    fn check_frequency(&self, frequency: Period) -> Result<(), Refusal> {
        let issue = |reason: String| Err(Refusal::issue("frequency", reason));
        let (every, interval) = (frequency.millis(), self.interval.millis());
        if every == 0 {
            return issue("Frequency must be greater than 0.".into());
        }
        if every % interval != 0 {
            return issue(format!(
                "Frequency ({frequency}) must be a multiple of interval ({}), including the interval itself.",
                self.interval
            ));
        }
        let times = every / interval;
        if times > MOST_FREQUENCY {
            return issue(format!(
                "Frequency multiple ({times}) exceeds the maximum allowed value ({MOST_FREQUENCY}). Frequency: \
                 {frequency}, Interval: {}.",
                self.interval
            ));
        }
        Ok(())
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
            "detection_interval": self.interval.render(),
            "detector_type": self.kind(),
            "rules": self.rules.iter().map(Rule::render).collect::<Vec<_>>(),
        });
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

fn shingles(fields: &Fields) -> Result<usize, Refusal> {
    let between = |name: &'static str, label: &str, most: i64, least: i64| {
        let value = fields.whole(name)?;
        match value {
            Some(value) if !(least..=most).contains(&value) => Err(Refusal::issue(
                name,
                format!("{label} must be between {least} and {most}. Got {value}."),
            )),
            value => Ok(value),
        }
    };
    let shingles = between("shingle_size", "Suggested shingle size", MOST_SHINGLES, 1)?;
    let season = between(
        "suggested_seasonality",
        "Suggested seasonality",
        2 * MOST_SHINGLES,
        2,
    )?;
    let shingles = shingles
        .or(season.map(|season| season / 2))
        .unwrap_or(SHINGLES);
    Ok(usize::try_from(shingles).unwrap_or(1))
}

fn history(fields: &Fields, shingles: usize) -> Result<usize, Refusal> {
    match fields.whole("history")? {
        None => Ok(FEWEST_ROWS + shingles),
        Some(history) if (1..=MOST_HISTORY).contains(&history) => {
            Ok(usize::try_from(history).unwrap_or(FEWEST_ROWS))
        }
        Some(_) => {
            let reason = format!("We cannot look back more than {MOST_HISTORY} intervals.");
            Err(Refusal::issue("history", reason))
        }
    }
}

fn check_result_index(index: &str) -> Result<(), Refusal> {
    let issue = |reason: String| Err(Refusal::issue("result_index", reason));
    if !index.starts_with(RESULT_PREFIX) {
        return issue(format!("Result index must start with {RESULT_PREFIX}"));
    }
    if index.len() > MOST_RESULT_INDEX {
        return issue(format!(
            "Result index name size must contains less than {MOST_RESULT_INDEX} characters"
        ));
    }
    let is_known = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_".contains(c);
    if !index.chars().all(is_known) {
        return issue(
            "Result index name has invalid character. Valid characters are a-z, 0-9, -(hyphen) and _(underscore)"
                .into(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests;
