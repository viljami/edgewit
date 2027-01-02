//! What a definition must not be.

use super::{Definition, Purpose};
use crate::{Refusal, feature::Feature, fields::Fields, period::Period};

const MOST_NAME: usize = 64;
const MOST_DESCRIPTION: usize = 1000;
const MOST_RESULT_INDEX: usize = 255;
const MOST_CATEGORIES: usize = 2;
const MOST_FREQUENCY: i64 = 10_000;

impl Definition {
    pub(super) fn check(&self, fields: &Fields) -> Result<(), Refusal> {
        if self.indices.is_empty() {
            return Err(Refusal::issue("indices", "Indices should be set"));
        }
        let source = fields
            .text("source_type")?
            .unwrap_or_default()
            .to_uppercase();
        if source == "PPL" || fields.get("ppl_source").is_some() {
            let noun = self.purpose.noun();
            let reason = format!("Edgewit does not support {noun}s with the source_type PPL");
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
            check_result_index(self.purpose, index)?;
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
        Feature::check(&self.features, self.purpose.most_features())?;
        if let Some(imputation) = &self.imputation {
            imputation.check(&self.enabled())?;
        }
        if self.interval.interval == 0 {
            let reason = match self.purpose {
                Purpose::Detect => "Detection interval must be a positive integer",
                Purpose::Forecast => "Forecast interval must be a positive integer",
            };
            return Err(Refusal::issue(self.purpose.interval(), reason));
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
            return Err(self.purpose.unfit("name", reason));
        }
        if self.name.len() > MOST_NAME {
            let reason =
                format!("Name should be shortened. The maximum limit is {MOST_NAME} characters.");
            return Err(self.purpose.unfit("name", reason));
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
}

fn check_result_index(purpose: Purpose, index: &str) -> Result<(), Refusal> {
    let issue = |reason: String| Err(Refusal::issue("result_index", reason));
    let prefix = purpose.result_prefix();
    if !index.starts_with(prefix) {
        return issue(format!("Result index must start with {prefix}"));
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
