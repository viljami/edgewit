//! The numbers of `rank_feature`, `rank_features` and `sparse_vector` fields (ADR 0233, 0512).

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

    /// Checks `value`, which is no list, for the `field` at `full`, a `rank_features` or `sparse_vector` one.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a value that is no object of numbers above 0, for a second number of a feature, and for the name
    /// of a token that is no number.
    pub(super) fn features(
        &self,
        field: &FieldType,
        full: &str,
        value: &Value,
    ) -> Result<(), IndexError> {
        let kind = field.name();
        let is_sparse = matches!(field, FieldType::SparseVector);
        let failed = |value: &Value, why| {
            if is_sparse {
                self.refusal(full, kind, value).with_caused_by(why)
            } else {
                IndexError::mapper_parsing("failed to parse").with_caused_by(why)
            }
        };
        let Some(features) = value.as_object() else {
            let why = format!(
                "[{kind}] fields must be json objects, expected a START_OBJECT but got: {}",
                token_of(value)
            );
            return Err(failed(value, IndexError::illegal_argument(why)));
        };
        let features = features.iter().filter(|(_, value)| !value.is_null());
        for (name, value) in features {
            self.named_feature(field, full, name, value)
                .map_err(|why| failed(value, why))?;
        }
        if is_sparse && !self.single.borrow_mut().insert(full.to_owned()) {
            return Err(IndexError::illegal_argument(format!(
                "DocValuesField \"{full}\" appears more than once in this document (only one value is allowed per field)"
            )));
        }
        Ok(())
    }

    fn named_feature(
        &self,
        field: &FieldType,
        full: &str,
        name: &str,
        value: &Value,
    ) -> Result<(), IndexError> {
        let kind = field.name();
        let is_sparse = matches!(field, FieldType::SparseVector);
        if !value.is_number() && !value.is_string() {
            return Err(IndexError::illegal_argument(format!(
                "[{kind}] fields take hashes that map a feature to a strictly positive float, but got unexpected token {}",
                token_of(value)
            )));
        }
        let number = read(value)?;
        let key = join(full, name);
        if !self.single.borrow_mut().insert(key.clone()) {
            let what = if is_sparse { "key" } else { "rank feature" };
            return Err(IndexError::illegal_argument(format!(
                "[{kind}] fields do not support indexing multiple values for the same {what} [{key}] in the same document"
            )));
        }
        kept(number, self.mappings.is_inverse(full), name, full)?;
        let why = match name.parse::<i32>() {
            Ok(number) if number < 0 => "fields should be text of non-negative integer",
            Err(_) => "fields should be valid integer",
            Ok(_) => return Ok(()),
        };
        if is_sparse {
            return Err(IndexError::illegal_argument(format!("[{kind}] {why}")));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
