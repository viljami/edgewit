//! The saved query of a `percolator` field.

use serde_json::Value;

use super::Walk;
use crate::{error::IndexError, search::percolate};

impl Walk<'_> {
    /// Checks `value`, which is no list, for the `percolator` field at `full`.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a second query, and for a value that is no query that runs on the index.
    pub(super) fn saved_query(&self, full: &str, value: &Value) -> Result<(), IndexError> {
        let failed = |why: IndexError| {
            let error = IndexError::mapper_parsing("failed to parse");
            if why.kind.is_plain() {
                error.with_caused_by(why)
            } else {
                error.rooted_in(why)
            }
        };
        if !self.single.borrow_mut().insert(full.to_owned()) {
            return Err(failed(IndexError::illegal_argument(
                "a document can only contain one percolator query",
            )));
        }
        percolate::check(&self.rules.on, self.mappings, value).map_err(failed)
    }
}

#[cfg(test)]
mod tests;
