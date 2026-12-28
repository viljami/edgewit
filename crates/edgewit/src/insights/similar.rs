//! Which indices a search reads, and which searches are like it.

use std::sync::Arc;

use edgewit_core::catalog::{Catalog, glob_matches};
use serde_json::Value;

use super::{
    Asked, settings,
    shape::{self, Fields},
};
use crate::cluster_settings::Store;

/// What the names of the indices have in them that OpenSearch keeps the top searches of each day in.
const KEPT: &str = "top_queries";

/// Whether the search `asked` does not count: it reads an excluded index, or only those of the top searches.
pub(super) fn is_excluded(settings: &Store, catalog: Option<&Arc<Catalog>>, asked: &Asked) -> bool {
    let mut named = asked.named().peekable();
    if named.peek().is_some() && named.all(|name| name.contains(KEPT)) {
        return true;
    }
    let excluded = settings::excluded(settings);
    let is_excluded = |name: &str| excluded.iter().any(|pattern| glob_matches(pattern, name));
    !excluded.is_empty() && indices(catalog, asked).iter().any(|name| is_excluded(name))
}

/// The names of the indices that `asked` reads; what it calls them if this node does not know them all.
fn indices(catalog: Option<&Arc<Catalog>>, asked: &Asked) -> Vec<String> {
    let expression = match asked.indices.as_str() {
        "" => "_all",
        names => names,
    };
    let found = catalog.and_then(|catalog| catalog.resolve(expression).ok());
    found.unwrap_or_else(|| asked.named().map(str::to_owned).collect())
}

/// The group of the searches like `asked`, if those count together. The types are those of its first index.
pub(super) fn group(
    settings: &Store,
    catalog: Option<&Arc<Catalog>>,
    asked: &Asked,
) -> Option<String> {
    if !settings::is_grouping(settings) {
        return None;
    }
    let has_types = settings.is_on(settings::BY_TYPE);
    let first = has_types
        .then(|| indices(catalog, asked).into_iter().next())
        .flatten();
    let meta = first.and_then(|name| catalog?.get(&name));
    let mappings = meta.map(|meta| meta.mappings.render());
    let type_of = |field: &str| type_of(mappings.as_ref()?, field);
    let fields = Fields {
        has_names: settings.is_on(settings::BY_NAME),
        type_of: has_types.then_some(&type_of),
    };
    let source = serde_json::from_slice(&asked.source).unwrap_or_default();
    Some(shape::group(&shape::of(&source, fields)))
}

/// The type of `field` in `mappings`. A name below a field that has no fields, as in a `flat_object`, has the type of that field.
fn type_of(mappings: &Value, field: &str) -> Option<String> {
    let mut within = mappings.get("properties")?;
    let mut names = field.split('.').peekable();
    while let Some(name) = names.next() {
        let found = within.get(name)?;
        within = match (found.get("properties"), found.get("fields")) {
            (Some(properties), _) => properties,
            (None, Some(fields)) if names.peek().is_some() => fields,
            _ => return found.get("type")?.as_str().map(str::to_owned),
        };
    }
    None
}

#[cfg(test)]
mod tests;
