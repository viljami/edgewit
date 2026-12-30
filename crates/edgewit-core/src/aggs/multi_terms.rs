//! The `multi_terms` aggregation: one bucket per combination of several fields' values, keyed by the values in
//! order, largest first. It runs as a [`composite`](super::composite) does, as a chain of `terms` aggregations, one
//! per field, whose buckets [`order`] sorts and cuts to `size`.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/multi-terms/>

use std::cmp::Ordering;

use serde_json::{Map, Value};

use super::{
    body,
    composite::{Composite, Row, SourceSpec},
    render::java_double,
    request::{AggKind, Order, Scoring},
    value_type::ValueType,
    weighted::{both_refused, config_script},
};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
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
                    check_source(field, item)?;
                    let (mut kind, mut source) = body::body("terms", "", &known(item))?;
                    source.scoring = Scoring::Zero;
                    if let AggKind::Terms {
                        size,
                        min_doc_count,
                        order,
                        ..
                    } = &mut kind
                    {
                        *size = usize::MAX;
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

/// The aggregation's result from the chain's `rows`, whose keys have one value per field, by position, and the documents
/// in the `other` buckets, those left out of `rows`.
#[must_use]
pub fn render(
    multi: &MultiTerms,
    sources: usize,
    mut rows: Vec<Row>,
    other: u64,
) -> Map<String, Value> {
    rows.retain(|row| count(&row.rest) >= multi.min_doc_count);
    rows.sort_by(|a, b| order(&multi.order, a, b));
    let cut = rows.iter().skip(multi.size);
    let other = other + cut.map(|row| count(&row.rest)).sum::<u64>();
    rows.truncate(multi.size);
    let buckets = rows
        .into_iter()
        .map(|mut row| {
            let key: Vec<Value> = (0..sources)
                .map(|number| row.key.remove(&number.to_string()).unwrap_or(Value::Null))
                .collect();
            let mut out = Map::new();
            out.insert("key_as_string".into(), Value::String(joined(&key)));
            out.insert("key".into(), Value::Array(key));
            out.extend(row.rest);
            Value::Object(out)
        })
        .collect();
    let mut out = Map::new();
    out.insert("doc_count_error_upper_bound".into(), Value::from(0));
    out.insert("sum_other_doc_count".into(), Value::from(other));
    out.insert("buckets".into(), Value::Array(buckets));
    out
}

/// Refuses `item`, one of the terms in `field`, without a field and a script, and one whose script cannot be read.
fn check_source(field: &Field, item: &Node) -> Result<(), IndexError> {
    let parts = item.fields().unwrap_or_default();
    if let Some(script) = parts.iter().find(|part| part.name == "script") {
        config_script("multi_terms", field, script)?;
    } else if item.fields().is_some() && !parts.iter().any(|part| part.name == "field") {
        return Err(both_refused("multi_terms", field, item.end, "null"));
    }
    Ok(())
}

/// `item` without a `value_type` of a name that OpenSearch does not know, which it passes over here alone.
fn known(item: &Node) -> Node {
    let mut item = item.clone();
    if let Kind::Object(fields) = &mut item.kind {
        fields.retain(|field| {
            let name = field.value.as_str();
            field.name != "value_type" || name.is_none_or(|name| ValueType::named(name).is_some())
        });
    }
    item
}

fn count(bucket: &Map<String, Value>) -> u64 {
    bucket.get("doc_count").and_then(Value::as_u64).unwrap_or(0)
}

/// The values joined with `|`, as OpenSearch's `key_as_string`.
fn joined(key: &[Value]) -> String {
    key.iter()
        .map(|value| match value {
            Value::String(text) => text.clone(),
            Value::Number(number) if number.is_f64() => {
                number.as_f64().map_or_else(String::new, java_double)
            }
            other => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join("|")
}

/// Orders two buckets by `orders` in turn, then by their keys ascending, as OpenSearch breaks ties.
fn order(orders: &[Order], a: &Row, b: &Row) -> Ordering {
    // A date does not sort as its text does, nor an address.
    let by_key = || a.places.cmp(&b.places);
    for order in orders {
        let (found, ascending) = match order {
            Order::Key { ascending } => (by_key(), *ascending),
            Order::Count { ascending } => (count(&a.rest).cmp(&count(&b.rest)), *ascending),
            Order::Metric { path, ascending } => (
                metric(&a.rest, path).total_cmp(&metric(&b.rest, path)),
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
