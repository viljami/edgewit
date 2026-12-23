//! The index blocks of a request's indices (ADR 0150).

use super::{Catalog, Indices};
use crate::{
    error::IndexError,
    settings::{Level, blocks},
};

impl Catalog {
    /// [`Catalog::resolve`] for a request that does what `level` says to the indices.
    ///
    /// # Errors
    ///
    /// Those of [`Catalog::resolve`] and [`blocks::check`].
    pub fn resolve_for(&self, expr: &str, level: Level) -> Result<Vec<String>, IndexError> {
        let names = self.resolve(expr)?;
        self.check_blocks(&names, level)?;
        Ok(names)
    }

    /// Refuses what `level` says a request does to the indices `names` while a block of one refuses it.
    ///
    /// # Errors
    ///
    /// Those of [`blocks::check`].
    pub fn check_blocks(&self, names: &[String], level: Level) -> Result<(), IndexError> {
        check_blocks(&self.lock(), names, level)
    }
}

/// [`Catalog::check_blocks`] over `indices`, for callers that already hold the lock.
pub(crate) fn check_blocks(
    indices: &Indices,
    names: &[String],
    level: Level,
) -> Result<(), IndexError> {
    blocks::check(names.iter().filter_map(|name| indices.get(name)), level)
}

#[cfg(test)]
mod tests;
