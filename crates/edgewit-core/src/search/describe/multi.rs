//! `multi_match` as Lucene shows it.

use super::{best, boosted, describe, presence};
use crate::{
    mapping::Mappings,
    search::{
        cross_fields::{self, Blended},
        multi_match::{MultiMatch, Type, each_field},
        query::Query,
    },
};

/// The queries that `query` runs on the fields the index has, without its own boost.
fn queries(mappings: &Mappings, query: &MultiMatch) -> Vec<Query> {
    let query = &MultiMatch {
        boost: 1.0,
        ..query.clone()
    };
    if query.kind == Type::CrossFields {
        return match cross_fields::rewrite(mappings, query) {
            Query::DisMax { queries, .. } if queries.is_empty() => queries,
            one => vec![one],
        };
    }
    let mut found = each_field(mappings, query);
    found.retain(|(field, _)| !presence::is_unmapped(mappings, field));
    found.into_iter().map(|(_, query)| query).collect()
}

/// The single query that `query` is, when it runs on one field or on fields that are searched as one.
pub(in crate::search) fn only(mappings: &Mappings, query: &MultiMatch) -> Option<Query> {
    let mut found = queries(mappings, query);
    if found.len() == 1 { found.pop() } else { None }
}

pub(super) fn shown(mappings: &Mappings, query: &MultiMatch) -> String {
    if let Some(only) = only(mappings, query) {
        return boosted(describe(&only, mappings), query.boost);
    }
    let found = queries(mappings, query);
    if found.is_empty() {
        return presence::unmapped("");
    }
    let tie_breaker = query.tie_breaker.unwrap_or(query.kind.tie_breaker());
    boosted(best(mappings, &found, tie_breaker), query.boost)
}

/// One word in several fields that are searched as one.
pub(super) fn blended(query: &Blended) -> String {
    let mut each: Vec<(&str, &str, f32)> = query.each().collect();
    each.sort_by_key(|&(field, word, _)| (field, word));
    let shown: Vec<String> = each
        .into_iter()
        .map(|(field, word, boost)| {
            let shown = format!("{field}:{word}");
            if (boost - 1.0).abs() < f32::EPSILON {
                shown
            } else {
                format!("{shown}^{}", super::java_float(boost))
            }
        })
        .collect();
    format!("blended(terms:[{}])", shown.join(", "))
}

#[cfg(test)]
mod tests;
