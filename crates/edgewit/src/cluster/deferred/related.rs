//! The search for the documents that a `children` or `parent` aggregation leads to (ADR 0232), as query DSL: what
//! `aggs::top_hits` in `edgewit-core` builds as a query on one node.

use std::collections::BTreeSet;

use edgewit_core::{
    aggs::joined::Joined,
    catalog::{Catalog, IndexMeta},
};
use serde_json::{Value, json};

use super::{Scope, scoped};
use crate::preference::Preference;

/// The search of the documents that others lead to.
pub(super) struct Related {
    pub index: String,
    pub preference: Preference,
    pub request: Value,
}

/// The documents that `joined` leads to from those that the request of `scope` finds within `conditions`. The filter
/// of an alias holds for the latter alone, so the search is one of the indices behind it.
pub(super) fn of(scope: Scope<'_>, joined: &Joined, conditions: &[Value]) -> Related {
    let catalog = scope.nodes.1.catalog();
    let names = catalog.resolve(scope.index).unwrap_or_default();
    let metas: Vec<IndexMeta> = names.iter().filter_map(|name| catalog.get(name)).collect();
    let found = matches(catalog, scope, conditions);
    let query = if joined.is_down {
        children(&joined.children, &found, &metas)
    } else {
        json!({"has_child": {"type": joined.children, "query": found, "ignore_unmapped": true}})
    };
    let request = json!({ "query": query });
    if catalog.filter_bodies(scope.index).is_empty() {
        return Related {
            index: scope.index.to_owned(),
            preference: scope.preference.clone(),
            request,
        };
    }
    Related {
        index: names.join(","),
        preference: Preference {
            shards: Some(shards(catalog, scope, &metas)),
            routing: None,
            copy: scope.preference.copy.clone(),
        },
        request,
    }
}

/// The documents with the relation `name` whose parents match `query`, each with the score 1.
fn children(name: &str, query: &Value, metas: &[IndexMeta]) -> Value {
    let families: BTreeSet<(&str, String)> = metas
        .iter()
        .filter_map(|meta| {
            let join = meta.mappings.join()?;
            Some((join.field, join.parent_of(name)?.to_owned()))
        })
        .collect();
    let families = families.into_iter().map(|(field, parent)| {
        json!({"bool": {"filter": [
            {"term": {field: name}},
            {"has_parent": {"parent_type": parent, "query": query, "ignore_unmapped": true}},
        ]}})
    });
    let families: Vec<Value> = families.collect();
    if families.is_empty() {
        return json!({"match_none": {}});
    }
    json!({"constant_score": {"filter": {"bool": {"should": families}}}})
}

/// What the request of `scope` finds within `conditions`, with its `min_score` and the filters of aliases.
fn matches(catalog: &Catalog, scope: Scope<'_>, conditions: &[Value]) -> Value {
    let mut query = scoped(scope.request, conditions);
    if let Some(least) = scope.request.get("min_score") {
        query = json!({"function_score": {"query": query, "min_score": least}});
    }
    let filters = catalog.filter_bodies(scope.index);
    if filters.is_empty() {
        return query;
    }
    let filters = filters.into_iter().map(|(index, mut one_of)| {
        one_of.push(json!({"bool": {"must_not": {"term": {"_index": index}}}}));
        json!({"bool": {"should": one_of}})
    });
    json!({"bool": {"must": query, "filter": filters.collect::<Vec<Value>>()}})
}

/// The numbers of the shards that the search of `scope` reads of `metas`.
fn shards(catalog: &Catalog, scope: Scope<'_>, metas: &[IndexMeta]) -> Vec<u32> {
    let only = scope.preference.only();
    let routes = catalog.routes(scope.index, only.routing.as_deref());
    let read = metas.iter().flat_map(|meta| {
        (0..meta.settings.number_of_shards).filter(|number| only.keeps(&routes, meta, *number))
    });
    read.collect::<BTreeSet<u32>>().into_iter().collect()
}
