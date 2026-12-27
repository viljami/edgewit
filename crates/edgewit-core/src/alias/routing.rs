//! The routing of an alias (ADR 0097): where a write or read through it goes, and which shards a search through it
//! reads, as OpenSearch's `Metadata.resolveIndexRouting` and `IndexNameExpressionResolver.resolveSearchRouting`
//! decide.
//! <https://docs.opensearch.org/3.10/im-plugin/index-alias/>

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::{Alias, names_index, reached};
use crate::{
    catalog::{IndexMeta, added},
    error::IndexError,
};

type Values = BTreeSet<String>;

impl Alias {
    /// Sets `routing`, `index_routing` or `search_routing`; the last two win over the first, in any order.
    pub(super) fn set_routing(
        &mut self,
        name: &str,
        key: &str,
        value: &Value,
    ) -> Result<(), IndexError> {
        let value = match value {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            Value::Null => return Ok(()),
            _ => {
                return Err(IndexError::illegal_argument(format!(
                    "[{key}] of alias [{name}] must be a string"
                )));
            }
        };
        if key != "search_routing" && value.contains(',') {
            return Err(IndexError::illegal_argument(format!(
                "alias [{name}] has several index routing values associated with it"
            )));
        }
        match key {
            "index_routing" => self.index_routing = Some(value),
            "search_routing" => self.search_routing = Some(value),
            _ => {
                self.index_routing.get_or_insert_with(|| value.clone());
                self.search_routing.get_or_insert(value);
            }
        }
        Ok(())
    }

    /// Whether it has a routing.
    #[must_use]
    pub const fn is_routed(&self) -> bool {
        self.index_routing.is_some() || self.search_routing.is_some()
    }
}

/// The routing of a document written or read as `name`, which `meta` is the index of: that of the alias `name`, else
/// `given`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` when the request gives another routing than its alias.
pub fn of_document(
    meta: &IndexMeta,
    name: &str,
    given: Option<&str>,
) -> Result<Option<String>, IndexError> {
    let own = meta
        .aliases
        .get(name)
        .and_then(|alias| alias.index_routing.as_deref());
    match (own, given) {
        (Some(own), Some(given)) if own != given => Err(IndexError::illegal_argument(format!(
            "Alias [{name}] has index routing associated with it [{own}], and was provided with routing value \
             [{given}], rejecting operation"
        ))),
        _ => Ok(own.or(given).map(str::to_owned)),
    }
}

/// The routing values whose shards a search reads in each index. An index that is not named is read whole.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Routes(BTreeMap<String, Values>);

impl Routes {
    /// Those of a search of `expr` with the `routing` parameter `given` (comma-separated values).
    ///
    /// Each alias adds its `search_routing` values for its indices, of which `given` keeps those it names too; an index
    /// left without a value is read whole. An index that `expr` also reaches by its name, by a pattern or by an alias
    /// without routing, takes `given` alone.
    #[must_use]
    pub fn new(indices: &BTreeMap<String, IndexMeta>, expr: &str, given: Option<&str>) -> Self {
        let given = given.map(values);
        let parts = added(expr);
        let mut routes = BTreeMap::new();
        for meta in indices.values() {
            let mut own: Option<Values> = None;
            let mut direct = false;
            for part in &parts {
                let routing = meta
                    .aliases
                    .get(part.text)
                    .filter(|_| part.keeps_name(part.text))
                    .and_then(|alias| alias.search_routing.as_deref())
                    .map(values)
                    .filter(|routing| !routing.is_empty());
                match routing {
                    Some(routing) => own.get_or_insert_default().extend(routing),
                    None => direct |= names_index(meta, part) || reached(meta, part).count() > 0,
                }
            }
            let read = match (own.filter(|_| !direct), &given) {
                (None, given) => given.clone(),
                (Some(own), None) => Some(own),
                (Some(own), Some(given)) => {
                    let both: Values = own.intersection(given).cloned().collect();
                    (!both.is_empty()).then_some(both)
                }
            };
            if let Some(values) = read {
                routes.insert(meta.name.clone(), values);
            }
        }
        Self(routes)
    }

    /// Whether shard `number` of `meta` is read.
    #[must_use]
    pub fn reach(&self, meta: &IndexMeta, number: u32) -> bool {
        self.0.get(&meta.name).is_none_or(|values| {
            let placement = meta.settings.placement();
            values
                .iter()
                .any(|value| placement.reached(value).contains(&number))
        })
    }
}

fn values(list: &str) -> Values {
    list.split(',')
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests;
