//! The shards a request on an index expression reads.

use super::Engine;
use crate::{
    error::IndexError,
    search::{Filters, Target},
    settings::Level,
};

impl Engine {
    /// The targets of a search on `expr`, and the alias filters of those reached only through filtered aliases
    /// ([`Catalog::resolve_filtered`]).
    ///
    /// # Errors
    ///
    /// Those of [`Engine::shown_targets`], and `cluster_block_exception` for an index with a read block.
    pub fn search_targets(&self, expr: &str) -> Result<(Vec<Target>, Filters), IndexError> {
        self.catalog.resolve_for(expr, Level::Read)?;
        self.shown_targets(expr)
    }

    /// [`Engine::search_targets`] for a request that reads no documents.
    ///
    /// # Errors
    ///
    /// Those of [`Engine::targets`].
    pub fn shown_targets(&self, expr: &str) -> Result<(Vec<Target>, Filters), IndexError> {
        let targets = self.targets(expr)?;
        let (_, filters) = self.catalog.resolve_filtered(expr)?;
        Ok((targets, filters))
    }
}
