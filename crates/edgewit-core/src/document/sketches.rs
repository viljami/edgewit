//! The sketches of `hll` fields (ADR 0394).

use serde_json::Value;

use super::{Walk, joined};
use crate::{
    error::IndexError,
    mapping::{FieldType, binary},
    sketch::{Broken, Stored},
};

impl Walk<'_> {
    /// Checks `value`, which is no list, for the `hll` field at `full` with this `precision`.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a value that is no sketch of that precision, and for the second one of a document.
    pub(super) fn sketch(
        &self,
        precision: u32,
        full: &str,
        value: &Value,
    ) -> Result<(), IndexError> {
        let refused = || self.refusal(full, FieldType::Hll(precision).name(), value);
        let bytes = value
            .as_str()
            .and_then(binary::decode)
            .ok_or_else(refused)?;
        let broken = format!("Invalid HLL++ sketch data for field [{full}]");
        let broken = IndexError::mapper_parsing(broken);
        let found = Stored::read(&bytes).map_err(|why| {
            refused().with_caused_by(match why {
                Broken::Short => broken,
                Broken::Wrong(why) => broken.with_caused_by(why),
            })
        })?;
        if found.precision != precision {
            return Err(refused().with_caused_by(IndexError::mapper_parsing(format!(
                "HLL++ sketch precision mismatch for field [{full}]: expected {precision}, got {}",
                found.precision
            ))));
        }
        if !self.single.borrow_mut().insert(full.to_owned()) {
            return Err(joined::twice_in(full));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
