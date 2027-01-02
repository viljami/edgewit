//! Indices that only grow (`plugins.security.compliance.immutable_indices`, ADR 0514): they take new documents, and
//! nobody changes or deletes one, nor closes or deletes the index, nor changes its aliases.
//! <https://docs.opensearch.org/latest/security/audit-logs/index/>

use std::{fmt, sync::OnceLock};

use super::Catalog;
use crate::error::IndexError;

/// Whether the index of a name is one.
type Names = Box<dyn Fn(&str) -> bool + Send + Sync>;

#[derive(Default)]
pub(super) struct Immutable(OnceLock<Names>);

impl fmt::Debug for Immutable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Immutable")
    }
}

impl Catalog {
    /// Keeps the indices whose names `are_kept` as they are, but for new documents. The first call counts.
    pub fn keep_unchanged(&self, are_kept: impl Fn(&str) -> bool + Send + Sync + 'static) {
        let _ = self.immutable.0.set(Box::new(are_kept));
    }

    /// Whether the index `name` is immutable.
    #[must_use]
    pub fn is_immutable(&self, name: &str) -> bool {
        self.immutable.0.get().is_some_and(|names| names(name))
    }

    /// Refuses a change of the indices `names` when one is immutable.
    ///
    /// # Errors
    ///
    /// OpenSearch's `security_exception`, a 403.
    pub fn check_mutable<'a>(
        &self,
        names: impl IntoIterator<Item = &'a String>,
    ) -> Result<(), IndexError> {
        if names.into_iter().any(|name| self.is_immutable(name)) {
            return Err(IndexError::security("Index is immutable"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
