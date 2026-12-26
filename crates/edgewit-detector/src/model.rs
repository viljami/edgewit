//! What learns one stream of rows: a forest, and how far it is.

use base64::{Engine as _, prelude::BASE64_STANDARD};
use edgewit_core::murmur::{murmur3, seeded};
use edgewit_forest::{Detector, Said};
use num_traits::AsPrimitive as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    definition::{Definition, FEWEST_ROWS},
    entity::Entity,
    fill::Imputation,
    row::Row,
    rule,
};

/// What OpenSearch starts the hash of an entity with.
const HASH_SEED: u64 = 42;

/// The bytes that a model takes in memory between two rows, for each feature and row of a point, and those that it
/// takes anyway.
const BYTES: (usize, usize) = (30_000, 130_000);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Model {
    forest: Detector,
    /// The end of the last row, whether there was something in it or not; 0 before the first.
    pub until: i64,
    /// The last values, for those that are missing.
    last: Vec<f64>,
}

/// What became of a row.
#[derive(Debug, Clone, PartialEq)]
pub struct Judged {
    pub said: Said,
    /// The values with others for those that are missing, and which these are. `None` without an imputation.
    pub filled: Option<(Vec<f64>, Vec<bool>)>,
}

impl Model {
    /// One that knows nothing, of the detector `id` and `entity`.
    #[must_use]
    pub fn new(detector: &Definition, id: &str) -> Self {
        let settings = detector.settings(murmur3(id.as_bytes()).0.cast_signed());
        Self {
            last: vec![0.0; settings.width],
            forest: Detector::new(settings),
            until: 0,
        }
    }

    /// Takes the next row. `None` when nothing can be said of it: too much is missing.
    pub fn take(&mut self, detector: &Definition, row: &Row) -> Option<Judged> {
        self.until = row.end;
        let width = self.last.len();
        let missing = || vec![f64::NAN; width];
        let values = if row.values.is_empty() {
            missing()
        } else {
            row.values.clone()
        };
        let is_missing: Vec<bool> = values.iter().map(|value| !value.is_finite()).collect();
        if detector.imputation.is_none() && is_missing.contains(&true) {
            return None;
        }
        let instead: Vec<f64> = match &detector.imputation {
            Some(Imputation::Previous) | None => self.last.clone(),
            Some(fill) => fill.values(&detector.enabled()),
        };
        let filled = values.iter().zip(&instead);
        let filled =
            filled.map(|(value, instead)| if value.is_finite() { *value } else { *instead });
        self.last = filled.collect();
        let said = self.forest.next(row.end / 1000, &values);
        Some(Judged {
            said,
            filled: detector
                .imputation
                .is_some()
                .then(|| (self.last.clone(), is_missing)),
        })
    }

    /// Follows the rules of `detector`, which may have changed.
    pub fn follow(&mut self, detector: &Definition) {
        self.forest
            .ignore(rule::ignored(&detector.rules, &detector.enabled()));
    }

    /// Takes less memory until the next row.
    pub fn rest(&mut self) {
        self.forest.rest();
    }

    /// How many rows it still needs before it says something of the next.
    #[must_use]
    pub fn needs(&self) -> u64 {
        (FEWEST_ROWS as u64).saturating_sub(self.forest.seen())
    }

    /// The model as a text, to keep it.
    ///
    /// # Errors
    ///
    /// It cannot be written.
    pub fn write(&self) -> Result<String, String> {
        let bytes = postcard::to_stdvec(self).map_err(|err| err.to_string())?;
        Ok(BASE64_STANDARD.encode(bytes))
    }

    /// The model that [`Model::write`] wrote.
    ///
    /// # Errors
    ///
    /// It is something else.
    pub fn read(text: &str) -> Result<Self, String> {
        let bytes = BASE64_STANDARD
            .decode(text)
            .map_err(|err| err.to_string())?;
        postcard::from_bytes(&bytes).map_err(|err| err.to_string())
    }
}

/// About how many bytes a model of `detector` takes in memory.
#[must_use]
pub fn bytes(detector: &Definition) -> usize {
    BYTES.1 + BYTES.0 * detector.enabled().len() * detector.shingles
}

/// The id of the model of the detector `id`, for `entity` when it has categories.
#[must_use]
pub fn model_id(id: &str, entity: Option<&Entity>) -> String {
    let Some(Entity(values)) = entity else {
        return format!("{id}_model_rcf_0");
    };
    let mut values: Vec<String> = values
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    values.sort();
    let (high, low) = seeded(values.join(",").as_bytes(), HASH_SEED);
    let mut bytes = high.to_be_bytes().to_vec();
    bytes.extend(low.to_be_bytes());
    let hash = base64::prelude::BASE64_URL_SAFE_NO_PAD.encode(bytes);
    format!("{id}_entity_{hash}")
}

/// How far a detector is that still needs `needs` rows, as its profile shows it.
#[must_use]
pub fn progress(detector: &Definition, needs: u64) -> Value {
    if needs == 0 {
        return json!({"percentage": "100%"});
    }
    let there: f64 = (FEWEST_ROWS as u64).saturating_sub(needs).as_();
    let all: f64 = FEWEST_ROWS.as_();
    json!({
        "percentage": format!("{:.0}%", 100.0 * there / all),
        "estimated_minutes_left": needs.cast_signed() * detector.interval.millis() / 60_000,
        "needed_shingles": needs,
    })
}

#[cfg(test)]
mod tests;
