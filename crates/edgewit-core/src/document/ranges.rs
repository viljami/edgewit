//! The ranges of a document (ADR 0224).

use serde_json::Value;

use super::{Walk, cut_short};
use crate::{
    error::IndexError,
    mapping::FieldType,
    ranges::{self, Skips},
};

impl Walk<'_> {
    /// Checks `value`, which the range field `field` at `full` takes when its ends are of the type `ends`.
    pub(super) fn range(
        &self,
        field: &FieldType,
        ends: &FieldType,
        full: &str,
        value: &Value,
    ) -> Result<(), IndexError> {
        let Err(unfit) = ranges::read(ends, full, value, self.mappings.coerces(full)) else {
            return Ok(());
        };
        if self.mappings.skips_malformed(full) {
            return match unfit.skips {
                Skips::Not => Err(cut_short()),
                Skips::Named | Skips::Silently => Ok(()),
            };
        }
        Err(self
            .refusal(full, field.name(), &unfit.shown)
            .with_caused_by(*unfit.why))
    }
}

#[cfg(test)]
mod tests;
