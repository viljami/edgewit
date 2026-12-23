//! The `filters` aggregation (M11): one bucket per named query, and an optional bucket for the documents none of
//! them match. Like `top_hits`, the aggregation engine never sees it ([`super::top_hits::strip`]): once the
//! buckets above it are known, each of its buckets runs as a search of the bucket's documents, the bucket's
//! query added, with its sub-aggregations.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/filters/>

use serde_json::{Map, Value};

use super::request::Agg;
use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
    search::{
        self, Target,
        query::{self, Bool, Query},
        request::SearchRequest,
    },
};

/// OpenSearch's key for the other bucket when `other_bucket_key` is not set.
const OTHER_KEY: &str = "_other_";

#[derive(Debug, Clone, PartialEq)]
pub struct Filters {
    /// The filters by key: sorted by key when they were named, else keyed `0`, `1`, … in order.
    pub filters: Vec<(String, Query)>,
    /// Named filters show their buckets as an object, anonymous ones as an array.
    pub keyed: bool,
    /// The other bucket's key, when it is shown.
    pub other: Option<String>,
}

/// Parses a `filters` body, as OpenSearch's `FiltersAggregationBuilder` does.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown key, `illegal_argument_exception` for no filters, and those of
/// the queries.
pub fn parse(name: &str, node: &Node) -> Result<super::request::AggKind, IndexError> {
    let mut filters = Vec::new();
    let mut keyed = false;
    let mut other_bucket = None;
    let mut other_key = None;
    for field in node.fields().unwrap_or_default() {
        match (field.name.as_str(), &field.value.kind) {
            ("other_bucket", Kind::Bool(flag)) => other_bucket = Some(*flag),
            ("other_bucket_key", Kind::String(key)) => other_key = Some(key.clone()),
            ("filters", Kind::Object(named)) => {
                for entry in named {
                    filters.push((entry.name.clone(), query::parse(&entry.value)?));
                }
                filters.sort_by(|a, b| a.0.cmp(&b.0));
                keyed = true;
            }
            ("filters", Kind::Array(items)) => {
                for (position, item) in items.iter().enumerate() {
                    filters.push((position.to_string(), query::parse(item)?));
                }
            }
            (key, _) => {
                let token = match &field.value.kind {
                    Kind::Bool(_) => "VALUE_BOOLEAN",
                    Kind::String(_) => "VALUE_STRING",
                    Kind::Number(_) => "VALUE_NUMBER",
                    Kind::Object(_) => "START_OBJECT",
                    Kind::Array(_) => "START_ARRAY",
                    Kind::Null => "VALUE_NULL",
                };
                return Err(IndexError::parsing(
                    format!("Unknown key for a {token} in [{name}]: [{key}]."),
                    field.value.pos,
                ));
            }
        }
    }
    if filters.is_empty() {
        return Err(IndexError::illegal_argument("[filters] cannot be empty."));
    }
    let other = other_bucket
        .unwrap_or(other_key.is_some())
        .then(|| other_key.unwrap_or_else(|| OTHER_KEY.to_owned()));
    Ok(super::request::AggKind::Filters(Filters {
        filters,
        keyed,
        other,
    }))
}

/// The rendered aggregation: each bucket counted and aggregated by a search of `targets` with `base`'s query, the
/// `conditions` of the buckets above, and the bucket's own query.
///
/// # Errors
///
/// Those of the searches.
pub fn run(
    targets: &[Target],
    base: &SearchRequest,
    conditions: &[Query],
    agg: &Agg,
    filters: &Filters,
) -> Result<Value, IndexError> {
    let mut buckets: Vec<(String, Value)> = Vec::new();
    for (key, query) in &filters.filters {
        buckets.push((
            key.clone(),
            bucket(targets, base, conditions, query.clone(), agg)?,
        ));
    }
    if let Some(key) = &filters.other {
        let none = Query::Bool(Bool {
            must_not: filters
                .filters
                .iter()
                .map(|(_, query)| query.clone())
                .collect(),
            boost: 1.0,
            ..Bool::default()
        });
        buckets.push((key.clone(), bucket(targets, base, conditions, none, agg)?));
    }
    let shown = if filters.keyed {
        Value::Object(buckets.into_iter().collect())
    } else {
        Value::Array(buckets.into_iter().map(|(_, bucket)| bucket).collect())
    };
    let mut out = Map::new();
    out.insert("buckets".to_owned(), shown);
    Ok(Value::Object(out))
}

fn bucket(
    targets: &[Target],
    base: &SearchRequest,
    conditions: &[Query],
    query: Query,
    agg: &Agg,
) -> Result<Value, IndexError> {
    let mut inner = conditions.to_vec();
    inner.push(query);
    let request = SearchRequest {
        query: super::top_hits::scoped(base, &inner),
        filters: base.filters.clone(),
        narrow: base.narrow.of_bucket(),
        size: 0,
        track_total_hits: Some(u64::MAX),
        aggs: (!agg.subs.is_empty()).then(|| agg.subs.clone()),
        ..SearchRequest::default()
    };
    let result = search::search(targets, &request)?;
    let (count, _) = result.total.unwrap_or_default();
    let mut out = Map::new();
    out.insert("doc_count".to_owned(), Value::from(count));
    out.extend(result.aggregations.unwrap_or_default());
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests;
