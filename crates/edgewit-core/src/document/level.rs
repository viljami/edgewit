//! How deep a document goes, and how many `nested` objects it has (ADR 0109).

use serde_json::Value;

use super::Walk;
use crate::{error::IndexError, fields, mapping::FieldType};

/// How many objects and arrays a value of a document is in, the document itself not counted.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Level {
    objects: u64,
    arrays: u64,
}

impl Walk<'_> {
    /// The level inside an object at `full`, one of the objects of a `nested` field when the field is one.
    ///
    /// # Errors
    ///
    /// OpenSearch's `mapper_parsing_exception` past `index.mapping.nested_objects.limit`, or past
    /// `index.mapping.depth.limit` at an object the index did not have before.
    pub(super) fn enter_object(&self, full: &str, at: Level) -> Result<Level, IndexError> {
        let objects = at.objects + 1;
        let known = || {
            matches!(
                fields::lookup(self.rules.known, full),
                Some(FieldType::Object(_))
            )
        };
        if objects >= self.rules.depth && !known() {
            return Err(self.too_deep("field"));
        }
        if self.mappings.is_nested(full) {
            self.nested.set(self.nested.get() + 1);
            let limit = self.rules.nested_objects;
            if self.nested.get() > limit {
                return Err(IndexError::mapper_parsing(format!(
                    "The number of nested documents has exceeded the allowed limit of [{limit}]. This limit can be set \
                     by changing the [index.mapping.nested_objects.limit] index level setting."
                )));
            }
        }
        Ok(Level { objects, ..at })
    }

    /// The level inside an array.
    ///
    /// # Errors
    ///
    /// OpenSearch's `mapper_parsing_exception` past `index.mapping.depth.limit`.
    pub(super) fn enter_array(&self, at: Level) -> Result<Level, IndexError> {
        let arrays = at.arrays + 1;
        if arrays > self.rules.depth {
            return Err(self.too_deep("nested array field"));
        }
        Ok(Level { arrays, ..at })
    }

    /// The arrays of a value no field maps: OpenSearch counts them, and skips what is in their objects.
    pub(super) fn unmapped(&self, value: &Value, at: Level) -> Result<(), IndexError> {
        let Value::Array(items) = value else {
            return Ok(());
        };
        let at = self.enter_array(at)?;
        items.iter().try_for_each(|item| self.unmapped(item, at))
    }

    fn too_deep(&self, what: &str) -> IndexError {
        let cause = IndexError::parse(format!(
            "The depth of the {what} has exceeded the allowed limit of [{}]. This limit can be set by changing the \
             [index.mapping.depth.limit] index level setting.",
            self.rules.depth
        ));
        IndexError::mapper_parsing("failed to parse").rooted_in(cause)
    }
}
