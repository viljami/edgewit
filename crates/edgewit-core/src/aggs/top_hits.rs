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
    breaker::{self, Charge},
    error::IndexError,
    json_tree::{self, Kind, Node},
    search::{
        self, Target,
        query::{Bool, Query},
        request::SearchRequest,
    },
    stop,
};

/// OpenSearch's default `size` for `top_hits`.
const DEFAULT_SIZE: i64 = 3;
/// The search-body keys `top_hits` takes.
const KEYS: &[&str] = &[
    "from",
    "size",
    "sort",
    "_source",
    "docvalue_fields",
    "fields",
    "stored_fields",
    "script_fields",
    "version",
    "seq_no_primary_term",
    "explain",
    "highlight",
    "track_scores",
];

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

/// Whether the aggregation runs as searches once the buckets above it are known: `top_hits` and `filters`.
fn is_deferred(agg: &Agg) -> bool {
    matches!(agg.kind, AggKind::TopHits(_) | AggKind::Filters(_))
}

/// Whether any of `aggs`, at any depth, is a `top_hits` or `filters`.
#[must_use]
pub fn has_deferred(aggs: &[Agg]) -> bool {
    aggs.iter()
        .any(|agg| is_deferred(agg) || has_deferred(&agg.subs))
}

/// `aggs` without their `top_hits` and `filters`, for the aggregation engine.
#[must_use]
pub fn strip(aggs: &[Agg]) -> Vec<Agg> {
    aggs.iter()
        .filter(|agg| !is_deferred(agg))
        .map(|agg| Agg {
            subs: strip(&agg.subs),
            ..agg.clone()
        })
        .collect()
}

/// Adds each `top_hits` and `filters` of `aggs` to `rendered` (the `aggregations` object), bucket by bucket, searching `targets`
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
    charge: &Charge,
) -> Result<(), IndexError> {
    if has_deferred(aggs) {
        fill_level(targets, base, &[], aggs, rendered, charge)?;
    }
    Ok(())
}

fn fill_level(
    targets: &[Target],
    base: &SearchRequest,
    filters: &[Query],
    aggs: &[Agg],
    rendered: &mut Map<String, Value>,
    charge: &Charge,
) -> Result<(), IndexError> {
    for agg in aggs {
        if let AggKind::TopHits(request) = &agg.kind {
            let shown = run(targets, base, filters, request)?;
            breaker::grew(breaker::size_of(&shown));
            charge.check(&agg.name)?;
            rendered.insert(agg.name.clone(), shown);
            continue;
        }
        if let AggKind::Filters(spec) = &agg.kind {
            let shown = super::filters::run(targets, base, filters, agg, spec)?;
            breaker::grew(breaker::size_of(&shown));
            charge.check(&agg.name)?;
            rendered.insert(agg.name.clone(), shown);
            continue;
        }
        if !has_deferred(&agg.subs) {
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
        let mut filled = 0;
        for bucket in buckets {
            if stop::shown() {
                break;
            }
            filled += 1;
            let Some(condition) = condition(agg, bucket) else {
                continue;
            };
            let mut inner = filters.to_vec();
            inner.push(condition);
            if let Value::Object(bucket) = bucket {
                fill_level(targets, base, &inner, &agg.subs, bucket, charge)?;
            }
        }
        keep_first(rendered.get_mut(&agg.name), filled);
    }
    Ok(())
}

/// Keeps the first `count` buckets of the rendered aggregation `shown`: a late search had no time to fill the others.
pub fn keep_first(shown: Option<&mut Value>, count: usize) {
    match shown.and_then(|shown| shown.get_mut("buckets")) {
        Some(Value::Array(buckets)) => buckets.truncate(count),
        Some(Value::Object(buckets)) if buckets.len() > count => {
            let mut place = 0;
            buckets.retain(|_, _| {
                place += 1;
                place <= count
            });
        }
        _ => {}
    }
}

/// The query that selects a bucket's documents, from its rendered key.
fn condition(agg: &Agg, bucket: &Value) -> Option<Query> {
    let dsl = condition_dsl(agg, bucket)?;
    let node = json_tree::parse(&dsl.to_string()).ok()?;
    search::query::parse(&node).ok()
}

/// The query, as query DSL, that selects a bucket's documents, from its rendered key: a `term` for a `terms`
/// bucket, a `range` for a histogram or range bucket.
#[must_use]
pub fn condition_dsl(agg: &Agg, bucket: &Value) -> Option<Value> {
    let field = agg.source.field.as_deref()?;
    let key = bucket.get("key");
    let range = |gte: Option<Value>, lt: Option<Value>, format: Option<&str>| {
        let mut bounds = Map::new();
        bounds.extend(gte.map(|gte| ("gte".to_owned(), gte)));
        bounds.extend(lt.map(|lt| ("lt".to_owned(), lt)));
        bounds.extend(format.map(|format| ("format".to_owned(), json!(format))));
        json!({"range": {field: bounds}})
    };
    Some(match &agg.kind {
        AggKind::Terms { .. } => {
            let value = match (bucket.get("key_as_string"), key?) {
                // Boolean keys show as 0 and 1, with the value as text.
                (Some(Value::String(text)), Value::Number(_))
                    if text == "true" || text == "false" =>
                {
                    json!(text == "true")
                }
                (_, key) => key.clone(),
            };
            json!({"term": {field: {"value": value}}})
        }
        AggKind::Histogram { interval, .. } => {
            let start = key?.as_f64()?;
            range(Some(json!(start)), Some(json!(start + interval)), None)
        }
        AggKind::DateHistogram { interval, zone, .. } => {
            let start = key?.as_i64()?;
            let end = interval.map_or(start, |interval| calendar::next_in(interval, zone, start));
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
    let request = SearchRequest {
        query: scoped(base, filters),
        filters: base.filters.clone(),
        narrow: base.narrow.of_bucket(),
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

/// `base`'s query, limited to the documents that match every one of `filters`.
pub(super) fn scoped(base: &SearchRequest, filters: &[Query]) -> Query {
    if filters.is_empty() {
        base.query.clone()
    } else {
        Query::Bool(Bool {
            must: vec![base.query.clone()],
            filter: filters.to_vec(),
            boost: 1.0,
            ..Bool::default()
        })
    }
}
