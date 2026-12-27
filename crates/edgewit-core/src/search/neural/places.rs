//! Where a search has queries.

use serde_json::{Map, Value};

use super::NAME;
use crate::search::neural_sparse;

/// Calls `visit` with each object of the search `body` that has a `neural` or a `neural_sparse` query, the one in the filter of another first.
pub fn each(body: &mut Value, visit: &mut dyn FnMut(&mut Map<String, Value>)) {
    let Some(body) = body.as_object_mut() else {
        return;
    };
    for (name, value) in body {
        match name.as_str() {
            "query" | "post_filter" => query(value, visit),
            "rescore" => every(value, &mut |rescore| {
                if let Some(value) = rescore.pointer_mut("/query/rescore_query") {
                    query(value, visit);
                }
            }),
            "aggs" | "aggregations" => aggregations(value, visit),
            _ => {}
        }
    }
}

/// Calls `visit` with `value`, or with each item when it is a list.
fn every(value: &mut Value, visit: &mut dyn FnMut(&mut Value)) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(visit),
        value => visit(value),
    }
}

/// The values of `value`, an object or a list.
fn values(value: &mut Value) -> Box<dyn Iterator<Item = &mut Value> + '_> {
    match value {
        Value::Array(items) => Box::new(items.iter_mut()),
        Value::Object(fields) => Box::new(fields.values_mut()),
        _ => Box::new(std::iter::empty()),
    }
}

/// The parameters of the query `kind` that are queries themselves, or lists of them.
fn params(kind: &str) -> &'static [&'static str] {
    match kind {
        "bool" => &["must", "should", "filter", "must_not"],
        "boosting" => &["positive", "negative"],
        "constant_score" => &["filter"],
        "dis_max" => &["queries"],
        "hybrid" => &["queries", "filter"],
        "nested" | "has_child" | "has_parent" | "function_score" | "script_score" => &["query"],
        _ => &[],
    }
}

fn query(value: &mut Value, visit: &mut dyn FnMut(&mut Map<String, Value>)) {
    let Some(clauses) = value.as_object_mut() else {
        return;
    };
    for (kind, body) in clauses.iter_mut() {
        for name in params(kind) {
            if let Some(inner) = body.get_mut(name) {
                every(inner, &mut |inner| query(inner, visit));
            }
        }
        match kind.as_str() {
            "function_score" => {
                for function in body.get_mut("functions").into_iter().flat_map(values) {
                    filter_of(function, visit);
                }
            }
            "knn" | NAME => values(body).for_each(|field| filter_of(field, visit)),
            _ => {}
        }
    }
    if clauses.contains_key(NAME) || clauses.contains_key(neural_sparse::NAME) {
        visit(clauses);
    }
}

fn filter_of(value: &mut Value, visit: &mut dyn FnMut(&mut Map<String, Value>)) {
    if let Some(filter) = value.get_mut("filter") {
        query(filter, visit);
    }
}

fn aggregations(value: &mut Value, visit: &mut dyn FnMut(&mut Map<String, Value>)) {
    for aggregation in values(value) {
        filter_of(aggregation, visit);
        for kind in ["filters", "adjacency_matrix"] {
            let filters = aggregation.get_mut(kind);
            if let Some(filters) = filters.and_then(|body| body.get_mut("filters")) {
                values(filters).for_each(|filter| query(filter, visit));
            }
        }
        for name in ["aggs", "aggregations"] {
            if let Some(inner) = aggregation.get_mut(name) {
                aggregations(inner, visit);
            }
        }
    }
}

#[cfg(test)]
mod tests;
