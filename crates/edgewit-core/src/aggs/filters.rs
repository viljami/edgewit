//! The `filters` aggregation (M11): one bucket per named query, and an optional bucket for the documents none of
//! them match. [`super::filter`] collects them.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/filters/>

use serde_json::{Map, Value, json};

use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
    search::query::{self, Bool, Query},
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

impl Filters {
    /// The keys of the buckets, in order.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        let named = self.filters.iter().map(|(key, _)| key.as_str());
        named.chain(self.other.as_deref())
    }

    /// The place of the bucket `key` names.
    #[must_use]
    pub fn place(&self, key: &str) -> Option<usize> {
        self.keys().position(|known| known == key)
    }

    /// The query of the documents in the bucket at `place`.
    #[must_use]
    pub fn query(&self, place: usize) -> Query {
        match self.filters.get(place) {
            Some((_, query)) => query.clone(),
            None => Query::Bool(Bool {
                must_not: self
                    .filters
                    .iter()
                    .map(|(_, query)| query.clone())
                    .collect(),
                boost: 1.0,
                ..Bool::default()
            }),
        }
    }

    /// The aggregation as the response shows it, `buckets` being the buckets in order.
    #[must_use]
    pub fn shown(&self, buckets: impl Iterator<Item = Value>) -> Value {
        if self.keyed {
            let keys = self.keys().map(str::to_owned);
            json!({"buckets": keys.zip(buckets).collect::<Map<_, _>>()})
        } else {
            json!({"buckets": buckets.collect::<Vec<_>>()})
        }
    }
}

#[cfg(test)]
mod tests;
