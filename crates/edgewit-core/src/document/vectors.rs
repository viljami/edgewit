//! The vectors of a document: one at most for a field, but for those in the objects of a `nested` field.

use serde_json::Value;

use super::Walk;
use crate::{error::IndexError, mapping::KnnField, vector::read::Refusal};

impl Walk<'_> {
    /// Checks the `value` of the `knn_vector` field at `full`.
    pub(super) fn vector(
        &self,
        field: &KnnField,
        full: &str,
        value: &Value,
    ) -> Result<(), IndexError> {
        if value.is_null() {
            return Ok(());
        }
        field
            .read(full, value)
            .map_err(|Refusal { cause, shown }| {
                let shown = shown.map_or(Value::Null, Value::from);
                self.refusal(full, "knn_vector", &shown)
                    .with_caused_by(*cause)
            })?;
        let mut outer = full.match_indices('.').map(|(dot, _)| &full[..dot]);
        if outer.any(|object| self.mappings.is_nested(object)) {
            return Ok(());
        }
        let mut seen = self.vectors.borrow_mut();
        if seen.iter().any(|path| path == full) {
            return Err(IndexError::illegal_argument(format!(
                "[NativeEngineKNNVectorWriter]VectorValuesField \"{full}\" appears more than once in this document (only one \
                 value is allowed per field)"
            )));
        }
        seen.push(full.to_owned());
        Ok(())
    }
}

#[cfg(test)]
mod tests;
