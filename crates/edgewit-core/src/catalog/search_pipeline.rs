//! The search pipeline that indices give the searches on them (ADR 0228).

use std::collections::BTreeSet;

use super::Catalog;
use crate::{
    catalog::{IndexMeta, resolve::Reach, resolve::resolve_in},
    search_pipeline::NONE,
};

impl Catalog {
    /// The `index.search.default_pipeline` of the indices that `expr` selects. Those without one have no say, and two
    /// that name different ones leave none.
    #[must_use]
    pub fn default_search_pipeline(&self, expr: &str) -> Option<String> {
        let indices = self.lock();
        let default = |meta: &IndexMeta| meta.settings.default_search_pipeline().map(str::to_owned);
        // Most catalogs have none, which saves reading the expression once more.
        indices.values().find_map(default)?;
        let selected = resolve_in(&indices, expr, Reach::Streams).ok()?;
        let metas = selected.iter().filter_map(|name| indices.get(name));
        let mut defaults: BTreeSet<String> = metas.filter_map(default).collect();
        let pipeline = defaults.pop_first()?;
        (defaults.is_empty() && pipeline != NONE).then_some(pipeline)
    }
}

#[cfg(test)]
mod tests;
