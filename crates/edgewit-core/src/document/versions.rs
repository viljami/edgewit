//! The values of `version` fields (ADR 0390).

use serde_json::Value;

use super::Walk;
use crate::{analysis::params, error::IndexError, mapping::FieldType, semver::Version};

impl Walk<'_> {
    /// Checks `value` for the `version` field at `full`, which `field` keeps.
    ///
    /// # Errors
    ///
    /// OpenSearch's for an object, and for a text that is no version.
    pub(super) fn version(
        &self,
        field: &FieldType,
        full: &str,
        value: &Value,
    ) -> Result<(), IndexError> {
        if value.is_object() {
            return self.no_text(field, full, value);
        }
        match Version::parse(&params::text(value)) {
            Ok(_) => Ok(()),
            Err(why) => {
                let kind = self.mappings.type_name(full, field);
                Err(self.refusal(full, kind, value).with_caused_by(why))
            }
        }
    }
}

#[cfg(test)]
mod tests;
