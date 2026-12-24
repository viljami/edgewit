//! The aliases through which an expression reaches an index, as `_search_shards` shows them.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{names_index, reached};
use crate::catalog::IndexMeta;

/// How an expression reaches an index.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Named {
    /// The aliases it names, sorted.
    pub aliases: Vec<String>,
    /// The filters of those aliases as they were given, unless it also reaches the index without one.
    pub filter: Option<Value>,
}

/// How `expr` reaches each of `indices`.
#[must_use]
pub fn named(indices: &BTreeMap<String, IndexMeta>, expr: &str) -> BTreeMap<String, Named> {
    let mut found = BTreeMap::new();
    for meta in indices.values() {
        let parts = || expr.split(',');
        let aliases: BTreeMap<_, _> = parts().flat_map(|part| reached(meta, part)).collect();
        let whole = parts().any(|part| names_index(meta, part));
        if aliases.is_empty() && !whole {
            continue;
        }
        let filters: Option<Vec<Value>> =
            aliases.values().map(|alias| alias.filter.clone()).collect();
        let filter = filters.filter(|_| !whole).map(|mut filters| {
            if filters.len() == 1 {
                filters.remove(0)
            } else {
                json!({ "bool": { "should": filters } })
            }
        });
        let aliases = aliases.into_keys().cloned().collect();
        found.insert(meta.name.clone(), Named { aliases, filter });
    }
    found
}

#[cfg(test)]
mod tests;
