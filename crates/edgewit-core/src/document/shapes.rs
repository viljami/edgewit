//! Checks the shapes of `geo_shape` fields (ADR 0199).

use serde_json::Value;

use super::Walk;
use crate::{
    error::IndexError,
    geo::shape::{self, pieces::Indexable},
    mapping::ShapeField,
};

impl Walk<'_> {
    /// Checks the one shape `value` of the field at `full`.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a value that is no shape, and for the second of an object: its doc values hold one.
    pub(super) fn shape(
        &self,
        field: &ShapeField,
        full: &str,
        value: &Value,
    ) -> Result<(), IndexError> {
        let how = field.reading();
        let read = shape::read(value, how).and_then(|shape| Indexable::of(&shape, how.right));
        if let Err(cause) = read {
            if self.mappings.skips_malformed(full) {
                return Ok(());
            }
            let error = IndexError::mapper_parsing(format!(
                "failed to parse field [{full}] of type [geo_shape]"
            ));
            // Of these causes, only a parse error is the root cause.
            return Err(if value.is_object() || value.is_string() {
                error.with_caused_by(cause)
            } else {
                error.rooted_in(cause)
            });
        }
        if self.mappings.has_doc_values(full) && !self.single.borrow_mut().insert(full.to_owned()) {
            return Err(IndexError::illegal_argument(format!(
                "DocValuesField \"{full}\" appears more than once in this document (only one value is allowed per \
                 field)"
            )));
        }
        Ok(())
    }

    /// Runs `check` on an object of a `nested` field, which is a document of its own.
    pub(super) fn apart(
        &self,
        check: impl FnOnce() -> Result<(), IndexError>,
    ) -> Result<(), IndexError> {
        let outside = self.single.take();
        let checked = check();
        self.single.replace(outside);
        checked
    }
}

#[cfg(test)]
mod tests;
