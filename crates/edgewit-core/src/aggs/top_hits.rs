//! The `top_hits` aggregation (T-153, ADR 0017): the best documents of each bucket. The aggregation engine never sees
//! it ([`strip`]); once the buckets are known, [`fill`] runs it as a search of the bucket's documents (the query, and
//! the bucket's key as a filter), so it sorts, pages and filters `_source` as `_search` does.
//! <https://docs.opensearch.org/3.10/aggregations/metric/top-hits/>

use serde_json::{Map, Value, json};

use super::{
    calendar,
    request::{Agg, AggKind},
};
use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
    search::{
        self, Target,
        query::{Bool, Query, Range},
        request::SearchRequest,
    },
};

/// OpenSearch's default `size` for `top_hits`.
const DEFAULT_SIZE: i64 = 3;
const KEYS: &[&str] = &["from", "size", "sort", "_source"];

/// Parses a `top_hits` body.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown key, and those of a search body for the keys it shares.
pub fn parse(node: &Node) -> Result<AggKind, IndexError> {
    let fields = node.fields().unwrap_or_default();
    if let Some(field) = fields
        .iter()
        .find(|field| !KEYS.contains(&field.name.as_str()))
    {
        let token = match &field.value.kind {
            Kind::Object(_) | Kind::Array(_) => "START_OBJECT",
            _ => field.value.token(),
        };
        return Err(IndexError::parsing(
            format!("Unknown key for a {token} in [{}].", field.name),
            field.value.pos,
        ));
    }
    let size = fields
        .iter()
        .all(|field| field.name != "size")
        .then_some(DEFAULT_SIZE);
    let request = search::request::search(Some(node), None, size)?;
    Ok(AggKind::TopHits(Box::new(request)))
}

fn is_top_hits(agg: &Agg) -> bool {
    matches!(agg.kind, AggKind::TopHits(_))
}

pub(crate) fn has_top_hits(aggs: &[Agg]) -> bool {
    aggs.iter()
        .any(|agg| is_top_hits(agg) || has_top_hits(&agg.subs))
}

/// `aggs` without their `top_hits`, for the aggregation engine. `None` when nothing else is left at the top.
#[must_use]
pub fn strip(aggs: &[Agg]) -> Vec<Agg> {
    aggs.iter()
        .filter(|agg| !is_top_hits(agg))
        .map(|agg| Agg {
            subs: strip(&agg.subs),
            ..agg.clone()
        })
        .collect()
}

/// Adds each `top_hits` of `aggs` to `rendered` (the `aggregations` object), bucket by bucket, searching `targets`
/// with `base`'s query and filters.
///
/// # Errors
///
/// Those of the searches.
pub fn fill(
    targets: &[Target],
    base: &SearchRequest,
    aggs: &[Agg],
    rendered: &mut Map<String, Value>,
) -> Result<(), IndexError> {
    if has_top_hits(aggs) {
        fill_level(targets, base, &[], aggs, rendered)?;
    }
    Ok(())
}

fn fill_level(
    targets: &[Target],
    base: &SearchRequest,
    filters: &[Query],
    aggs: &[Agg],
    rendered: &mut Map<String, Value>,
) -> Result<(), IndexError> {
    for agg in aggs {
        if let AggKind::TopHits(request) = &agg.kind {
            rendered.insert(agg.name.clone(), run(targets, base, filters, request)?);
            continue;
        }
        if !has_top_hits(&agg.subs) {
            continue;
        }
        let buckets = match rendered
            .get_mut(&agg.name)
            .and_then(|value| value.get_mut("buckets"))
        {
            Some(Value::Array(buckets)) => buckets.iter_mut().collect::<Vec<_>>(),
            Some(Value::Object(buckets)) => buckets.values_mut().collect(),
            _ => Vec::new(),
        };
        for bucket in buckets {
            let Some(condition) = condition(agg, bucket) else {
                continue;
            };
            let mut inner = filters.to_vec();
            inner.push(condition);
            if let Value::Object(bucket) = bucket {
                fill_level(targets, base, &inner, &agg.subs, bucket)?;
            }
        }
    }
    Ok(())
}

/// The query that selects a bucket's documents, from its rendered key.
fn condition(agg: &Agg, bucket: &Value) -> Option<Query> {
    let field = agg.source.field.clone()?;
    let key = bucket.get("key");
    let range = |gte: Option<Value>, lt: Option<Value>, format: Option<&str>| {
        Query::Range(Range {
            field: field.clone(),
            gte,
            lt,
            format: format.map(str::to_owned),
            boost: 1.0,
            ..Range::default()
        })
    };
    Some(match &agg.kind {
        AggKind::Terms { .. } => Query::Term {
            field: field.clone(),
            value: match (bucket.get("key_as_string"), key?) {
                // Boolean keys show as 0 and 1, with the value as text.
                (Some(Value::String(text)), Value::Number(_))
                    if text == "true" || text == "false" =>
                {
                    json!(text == "true")
                }
                (_, key) => key.clone(),
            },
            boost: 1.0,
        },
        AggKind::Histogram { interval, .. } => {
            let start = key?.as_f64()?;
            range(Some(json!(start)), Some(json!(start + interval)), None)
        }
        AggKind::DateHistogram { interval, .. } => {
            let start = key?.as_i64()?;
            let end = interval.map_or(start, |interval| calendar::next(interval, start));
            range(Some(json!(start)), Some(json!(end)), Some("epoch_millis"))
        }
        AggKind::Range { .. } => range(
            bucket.get("from").cloned(),
            bucket.get("to").cloned(),
            bucket
                .get("from_as_string")
                .or(bucket.get("to_as_string"))
                .map(|_| "epoch_millis"),
        ),
        _ => return None,
    })
}

fn run(
    targets: &[Target],
    base: &SearchRequest,
    filters: &[Query],
    request: &SearchRequest,
) -> Result<Value, IndexError> {
    let query = if filters.is_empty() {
        base.query.clone()
    } else {
        Query::Bool(Bool {
            must: vec![base.query.clone()],
            filter: filters.to_vec(),
            boost: 1.0,
            ..Bool::default()
        })
    };
    let request = SearchRequest {
        query,
        filters: base.filters.clone(),
        track_total_hits: Some(u64::MAX),
        aggs: None,
        ..request.clone()
    };
    let result = search::search(targets, &request)?;
    let (total, _) = result.total.unwrap_or_default();
    Ok(json!({"hits": {
        "total": {"value": total, "relation": "eq"},
        "max_score": result.max_score.unwrap_or(Value::Null),
        "hits": result.hits,
    }}))
}
