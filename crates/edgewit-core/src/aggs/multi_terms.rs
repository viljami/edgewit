//! The `multi_terms` aggregation: one bucket per combination of several fields' values, keyed by the values in
//! order, largest first. It runs as a [`composite`](super::composite) does, as a chain of `terms` aggregations, one
//! per field, whose buckets [`order`] sorts and cuts to `size`.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/multi-terms/>

use std::cmp::Ordering;

use serde_json::{Map, Value};

use super::{
    body,
    composite::{Composite, SourceSpec, value_order},
    request::{AggKind, Order},
};
use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
};

/// What `multi_terms` adds to its chain: how many buckets, the fewest documents in one, and their order.
#[derive(Debug, Clone, PartialEq)]
pub struct MultiTerms {
    pub size: usize,
    pub min_doc_count: u64,
    pub order: Vec<Order>,
}

/// Parses the `multi_terms` body of the aggregation `name`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown field, a bad value or fewer than two terms.
pub fn parse(name: &str, node: &Node) -> Result<AggKind, IndexError> {
    let mut sources = Vec::new();
    let mut multi = MultiTerms {
        size: 10,
        min_doc_count: 1,
        order: vec![Order::Count { ascending: false }],
    };
    for field in node.fields().unwrap_or_default() {
        match (field.name.as_str(), &field.value.kind) {
            ("terms", Kind::Array(items)) => {
                if items.len() < 2 {
                    return Err(IndexError::x_content(
                        field.value.end,
                        "multi_terms",
                        "failed to parse field [terms]",
                        Some(IndexError::illegal_argument(format!(
                            "multi term aggregation must has at least 2 terms. Found [{}] in [{name}] Use terms \
                             aggregation for single term aggregation",
                            items.len()
                        ))),
                    ));
                }
                for (number, item) in items.iter().enumerate() {
                    let (mut kind, source) = body::body("terms", "", item)?;
                    if let AggKind::Terms {
                        size,
                        min_doc_count,
                        order,
                        ..
                    } = &mut kind
                    {
                        *size = super::composite::SOURCE_BUCKETS;
                        *min_doc_count = 1;
                        *order = vec![Order::Key { ascending: true }];
                    }
                    sources.push(SourceSpec {
                        name: number.to_string(),
                        kind,
                        source,
                        descending: false,
                        missing: None,
                        is_order_alone: false,
                    });
                }
            }
            ("size", Kind::Number(number)) => {
                multi.size = number
                    .as_u64()
                    .and_then(|size| usize::try_from(size).ok())
                    .filter(|&size| size > 0)
                    .ok_or_else(|| body::invalid("multi_terms", field))?;
            }
            ("min_doc_count", Kind::Number(number)) => {
                multi.min_doc_count = number
                    .as_u64()
                    .ok_or_else(|| body::invalid("multi_terms", field))?;
            }
            ("order", _) => multi.order = super::order::parse("multi_terms", field)?,
            ("shard_size" | "shard_min_doc_count", Kind::Number(_))
            | ("show_term_doc_count_error", Kind::Bool(_)) => {}
            ("terms" | "size" | "min_doc_count" | "shard_size" | "shard_min_doc_count", _) => {
                return Err(body::invalid("multi_terms", field));
            }
            _ => return Err(body::unknown("multi_terms", field)),
        }
    }
    if sources.is_empty() {
        return Err(IndexError::illegal_argument(format!(
            "Required [terms] for the [multi_terms] aggregation [{name}]"
        )));
    }
    Ok(AggKind::Composite(Box::new(Composite {
        sources,
        size: usize::MAX,
        after: None,
        multi: Some(multi),
    })))
}

/// The aggregation's result from the chain's `rows`, each a bucket's key (one value per field, by position) and the
/// rest of the bucket, and the documents in the `other` buckets, those left out of `rows`.
#[must_use]
pub fn render(
    multi: &MultiTerms,
    sources: usize,
    rows: Vec<(Map<String, Value>, Map<String, Value>)>,
    other: u64,
) -> Map<String, Value> {
    let mut rows: Vec<(Vec<Value>, Map<String, Value>)> = rows
        .into_iter()
        .map(|(key, bucket)| {
            let values = (0..sources)
                .map(|number| key.get(&number.to_string()).cloned().unwrap_or(Value::Null))
                .collect();
            (values, bucket)
        })
        .filter(|(_, bucket)| count(bucket) >= multi.min_doc_count)
        .collect();
    rows.sort_by(|a, b| order(&multi.order, a, b));
    let cut = rows.iter().skip(multi.size);
    let other = other + cut.map(|(_, bucket)| count(bucket)).sum::<u64>();
    rows.truncate(multi.size);
    let buckets = rows
        .into_iter()
        .map(|(key, bucket)| {
            let mut out = Map::new();
            out.insert("key_as_string".into(), Value::String(joined(&key)));
            out.insert("key".into(), Value::Array(key));
            out.extend(bucket);
            Value::Object(out)
        })
        .collect();
    let mut out = Map::new();
    out.insert("doc_count_error_upper_bound".into(), Value::from(0));
    out.insert("sum_other_doc_count".into(), Value::from(other));
    out.insert("buckets".into(), Value::Array(buckets));
    out
}

fn count(bucket: &Map<String, Value>) -> u64 {
    bucket.get("doc_count").and_then(Value::as_u64).unwrap_or(0)
}

/// The values joined with `|`, as OpenSearch's `key_as_string`.
fn joined(key: &[Value]) -> String {
    key.iter()
        .map(|value| match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join("|")
}

/// Orders two buckets by `orders` in turn, then by their keys ascending, as OpenSearch breaks ties.
fn order(
    orders: &[Order],
    a: &(Vec<Value>, Map<String, Value>),
    b: &(Vec<Value>, Map<String, Value>),
) -> Ordering {
    let by_key = || {
        a.0.iter()
            .zip(&b.0)
            .map(|(a, b)| value_order(Some(a), Some(b)))
            .find(|order| order.is_ne())
            .unwrap_or(Ordering::Equal)
    };
    for order in orders {
        let (found, ascending) = match order {
            Order::Key { ascending } => (by_key(), *ascending),
            Order::Count { ascending } => (count(&a.1).cmp(&count(&b.1)), *ascending),
            Order::Metric { path, ascending } => (
                metric(&a.1, path).total_cmp(&metric(&b.1, path)),
                *ascending,
            ),
        };
        let found = if ascending { found } else { found.reverse() };
        if found.is_ne() {
            return found;
        }
    }
    by_key()
}

/// A sub-aggregation's value at `path` (`name` or `name.stat`) in `bucket`; missing values sort lowest.
fn metric(bucket: &Map<String, Value>, path: &str) -> f64 {
    let (name, stat) = path.split_once('.').unwrap_or((path, "value"));
    bucket
        .get(name)
        .and_then(|agg| agg.get(stat))
        .and_then(Value::as_f64)
        .unwrap_or(f64::NEG_INFINITY)
}

#[cfg(test)]
mod tests;
