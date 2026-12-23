//! The shards a request on an index expression reads.

use super::Engine;
use crate::{
    error::IndexError,
    search::{Filters, Target},
};

impl Engine {
    /// The targets of a search on `expr`, and the alias filters of those reached only through filtered aliases
    /// ([`Catalog::resolve_filtered`]).
    ///
    /// # Errors
    ///
    /// Those of [`Engine::targets`].
    pub fn search_targets(&self, expr: &str) -> Result<(Vec<Target>, Filters), IndexError> {
        let targets = self.targets(expr)?;
        let (_, filters) = self.catalog.resolve_filtered(expr)?;
        Ok((targets, filters))
    }
}
