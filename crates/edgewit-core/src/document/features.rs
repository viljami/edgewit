//! The numbers of `rank_feature` and `rank_features` fields (ADR 0227).

use serde_json::Value;

use super::{Walk, cause, join};
use crate::{
    error::IndexError,
    features::{kept, read},
    json_tree::token_of,
    mapping::FieldType,
};

/// The field in which OpenSearch indexes every `rank_feature`.
const FEATURE: &str = "_feature";

impl Walk<'_> {
    /// Checks `value`, one number, for the `rank_feature` field at `full`.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a value that is no number above 0, and for the second of a document.
    pub(super) fn feature(&self, full: &str, value: &Value) -> Result<(), IndexError> {
        self.one_feature(full, value).map_err(|why| {
            self.refusal(full, FieldType::RankFeature.name(), value)
                .with_caused_by(why)
        })
    }

    fn one_feature(&self, full: &str, value: &Value) -> Result<(), IndexError> {
        if !value.is_number() && !value.is_string() {
            return Err(cause::no_number(value));
        }
        let number = read(value)?;
        if !self.single.borrow_mut().insert(full.to_owned()) {
            return Err(IndexError::illegal_argument(format!(
                "[rank_feature] fields do not support indexing multiple values for the same field [{full}] in the same \
                 document"
            )));
        }
        kept(number, self.mappings.is_inverse(full), full, FEATURE).map(drop)
    }

    /// Checks `value`, which is no list, for the `rank_features` field at `full`.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a value that is no object of numbers above 0, and for a second number of a feature.
    pub(super) fn features(&self, full: &str, value: &Value) -> Result<(), IndexError> {
        let failed = |why| IndexError::mapper_parsing("failed to parse").with_caused_by(why);
        let Some(features) = value.as_object() else {
            return Err(failed(IndexError::illegal_argument(format!(
                "[rank_features] fields must be json objects, expected a START_OBJECT but got: {}",
                token_of(value)
            ))));
        };
        let mut features = features.iter().filter(|(_, value)| !value.is_null());
        features.try_for_each(|(name, value)| self.named_feature(full, name, value).map_err(failed))
    }

    fn named_feature(&self, full: &str, name: &str, value: &Value) -> Result<(), IndexError> {
        if !value.is_number() && !value.is_string() {
            return Err(IndexError::illegal_argument(format!(
                "[rank_features] fields take hashes that map a feature to a strictly positive float, but got unexpected \
                 token {}",
                token_of(value)
            )));
        }
        let number = read(value)?;
        let key = join(full, name);
        if !self.single.borrow_mut().insert(key.clone()) {
            return Err(IndexError::illegal_argument(format!(
                "[rank_features] fields do not support indexing multiple values for the same rank feature [{key}] in the \
                 same document"
            )));
        }
        kept(number, self.mappings.is_inverse(full), name, full).map(drop)
    }
}

#[cfg(test)]
mod tests;
