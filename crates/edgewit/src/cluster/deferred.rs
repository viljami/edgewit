//! `top_hits` aggregations over the nodes of a cluster (ADR 0093). The shards never run them
//! ([`edgewit_core::aggs::top_hits::strip`]); once the buckets are reduced, the coordinating node runs each as a
//! search over the cluster, as one node does over its shards: the request's query, limited to the bucket by its key
//! ([`edgewit_core::aggs::top_hits::condition_dsl`]).

use std::{collections::BTreeMap, sync::Arc};

use axum::response::Response;
use edgewit_core::{
    aggs::{
        adjacency::Matrix,
        filters::Filters,
        plan::{Plan, resolve},
        request::{Agg, AggKind},
        top_hits::{
            condition_dsl, has_deferred, in_order, keep_first, length, picked,
            scope::Scope as Bucket,
        },
    },
    catalog::IndexMeta,
    engine::Engine,
    restrict::mask::{self, Masked},
    search::request,
};
use serde_json::{Map, Value, json};

use super::{
    Cluster,
    search::{answer, failed::whole, late::Left},
};
use crate::{error::OpenSearchError, preference::Preference, security::restrictions::Reader};

mod objects;
mod related;

type Nodes<'a> = (&'a Arc<Cluster>, &'a Arc<Engine>, &'a Reader);

/// What the searches for the buckets of one request share.
#[derive(Clone, Copy)]
struct Scope<'a> {
    nodes: Nodes<'a>,
    /// The index pattern, and the shards of it that the request reads.
    index: &'a str,
    preference: &'a Preference,
    request: &'a Value,
    left: &'a Left,
    /// What the user sees fields through.
    masks: &'a [Masked],
}

/// The aggregations of a request with `top_hits`, how they show their values, and what masks these for the user.
pub struct Waiting {
    aggs: Vec<Agg>,
    plans: Vec<Plan>,
    masks: Vec<Masked>,
}

impl Waiting {
    /// `aggs`, if there are `top_hits` among them, over the indices `metas`.
    #[must_use]
    pub fn of(aggs: Option<Vec<Agg>>, metas: &BTreeMap<String, IndexMeta>) -> Option<Self> {
        let aggs = aggs.filter(|aggs| has_deferred(aggs))?;
        let first = metas.values().next();
        let plans = first.and_then(|first| resolve(&aggs, &first.mappings, None).ok());
        Some(Self {
            plans: plans.unwrap_or_default(),
            masks: mask::of(metas.values()),
            aggs,
        })
    }
}

/// Adds each `top_hits` of `aggs` to the `aggregations` of `body`, the reduced answer of `raw`, and runs the pipelines
/// that waited for them.
///
/// # Errors
///
/// Those of the searches and the pipelines.
pub async fn fill(
    nodes: Nodes<'_>,
    (index, raw, preference): (&str, &[u8], &Preference),
    (waiting, left): (Option<Waiting>, &Left),
    body: &mut Value,
) -> Result<(), Response> {
    let Some(Waiting { aggs, plans, masks }) = waiting else {
        return Ok(());
    };
    let raw: Value = serde_json::from_slice(raw).unwrap_or_else(|_| json!({}));
    let Some(Value::Object(rendered)) = body.get_mut("aggregations") else {
        return Ok(());
    };
    let scope = Scope {
        nodes,
        index,
        preference,
        request: &raw,
        left,
        masks: &masks,
    };
    level(scope, &Bucket::default(), &aggs, subs(&raw), rendered).await?;
    edgewit_core::aggs::pipeline::run((&aggs, &plans), rendered, &nodes.1.shelf())
        .map_err(|err| OpenSearchError::from(err).into())
}

/// The sub-aggregations of a request body or of an aggregation, by name.
fn subs(raw: &Value) -> &Map<String, Value> {
    static NONE: std::sync::LazyLock<Map<String, Value>> = std::sync::LazyLock::new(Map::new);
    raw.get("aggs")
        .or_else(|| raw.get("aggregations"))
        .and_then(Value::as_object)
        .unwrap_or(&NONE)
}

/// Fills one level of aggregations, those inside `within`.
async fn level(
    scope: Scope<'_>,
    within: &Bucket<Value>,
    aggs: &[Agg],
    raws: &Map<String, Value>,
    rendered: &mut Map<String, Value>,
) -> Result<(), Response> {
    for agg in aggs {
        let raw = raws.get(&agg.name).unwrap_or(&Value::Null);
        match &agg.kind {
            AggKind::TopHits(request) => {
                let options = &raw["top_hits"];
                let shown = if within.levels().is_empty() {
                    top_hits(scope, &within.conditions(), options).await?
                } else {
                    let count = rendered.get("doc_count").cloned().unwrap_or_default();
                    objects::top_hits(scope, within, (request, options), &count).await?
                };
                rendered.insert(agg.name.clone(), shown);
            }
            _ if !has_deferred(&agg.subs) => {}
            AggKind::Global => {
                let every = json!({});
                let scope = Scope {
                    request: &every,
                    ..scope
                };
                if let Some(Value::Object(bucket)) = rendered.get_mut(&agg.name) {
                    Box::pin(level(
                        scope,
                        &Bucket::default(),
                        &agg.subs,
                        subs(raw),
                        bucket,
                    ))
                    .await?;
                }
            }
            AggKind::Joined(joined) => {
                if let Some(Value::Object(bucket)) = rendered.get_mut(&agg.name) {
                    let related = related::of(scope, joined, &within.conditions());
                    let scope = Scope {
                        index: &related.index,
                        preference: &related.preference,
                        request: &related.request,
                        ..scope
                    };
                    Box::pin(level(
                        scope,
                        &Bucket::default(),
                        &agg.subs,
                        subs(raw),
                        bucket,
                    ))
                    .await?;
                }
            }
            kind if kind.is_single() => {
                let inner = match kind {
                    AggKind::Filter(_) => Some(within.with(raw["filter"].clone())),
                    _ => within.to(kind).or_else(|| {
                        let picked = rendered.get_mut(&agg.name).and_then(picked::take);
                        let condition =
                            picked.or_else(|| condition_dsl(agg, &Value::Null, None, &[]));
                        Some(within.with(condition?))
                    }),
                };
                if let (Some(inner), Some(Value::Object(bucket))) =
                    (inner, rendered.get_mut(&agg.name))
                {
                    Box::pin(level(scope, &inner, &agg.subs, subs(raw), bucket)).await?;
                }
            }
            kind => {
                let length = length(rendered.get(&agg.name));
                let buckets = buckets(kind, rendered.get_mut(&agg.name));
                let mut filled = 0;
                for (place, bucket) in buckets.into_iter().enumerate() {
                    if scope.left.over() {
                        break;
                    }
                    filled += 1;
                    let condition = match kind {
                        AggKind::Filters(spec) => filter_at(spec, raw, place),
                        AggKind::Adjacency(matrix) => shared_at(matrix, raw, bucket),
                        _ => condition_dsl(agg, bucket, length.as_deref(), scope.masks),
                    };
                    let Some(condition) = condition else {
                        continue;
                    };
                    let inner = within.with(condition);
                    if let Value::Object(bucket) = bucket {
                        Box::pin(level(scope, &inner, &agg.subs, subs(raw), bucket)).await?;
                    }
                }
                keep_first(rendered.get_mut(&agg.name), filled);
            }
        }
    }
    Ok(())
}

/// The buckets that `rendered`, the result of an aggregation of the kind `kind`, holds.
fn buckets<'a>(kind: &AggKind, rendered: Option<&'a mut Value>) -> Vec<&'a mut Value> {
    match rendered.and_then(|value| value.get_mut("buckets")) {
        Some(Value::Array(buckets)) => buckets.iter_mut().collect(),
        Some(Value::Object(buckets)) => match kind {
            AggKind::Filters(spec) => in_order(spec, buckets),
            _ => buckets.values_mut().collect(),
        },
        _ => Vec::new(),
    }
}

/// A `top_hits`: a search of the bucket's documents with the aggregation's options (3 hits by default).
async fn top_hits(
    scope: Scope<'_>,
    conditions: &[Value],
    options: &Value,
) -> Result<Value, Response> {
    let mut body = options.as_object().cloned().unwrap_or_default();
    body.entry("size").or_insert(json!(3));
    // Hits sorted by a field are not scored again, as on one node.
    let sorted = body
        .get("sort")
        .is_some_and(|sort| sort.as_array().is_none_or(|sorts| !sorts.is_empty()));
    if let Some(rescore) = scope.request.get("rescore").filter(|_| !sorted) {
        body.insert("rescore".to_owned(), rescore.clone());
    }
    let found = search(scope, conditions, body).await?;
    let hits = &found["hits"];
    Ok(
        json!({"hits": {"total": hits["total"], "max_score": hits["max_score"], "hits": hits["hits"]}}),
    )
}

/// The query, as the request spells it, of the documents in the bucket at `place` of a `filters`.
fn filter_at(spec: &Filters, raw: &Value, place: usize) -> Option<Value> {
    let given = &raw["filters"]["filters"];
    let query = |(at, (key, _)): (usize, &(String, _))| match given {
        Value::Array(items) => items.get(at).cloned(),
        _ => given.get(key).cloned(),
    };
    if let Some(filter) = spec.filters.get(place) {
        return query((place, filter));
    }
    let all: Vec<Value> = spec.filters.iter().enumerate().filter_map(query).collect();
    Some(json!({"bool": {"must_not": all}}))
}

/// The query, as the request spells its parts, of the documents in `bucket` of an `adjacency_matrix`.
fn shared_at(matrix: &Matrix, raw: &Value, bucket: &Value) -> Option<Value> {
    let key = bucket["key"].as_str()?;
    let given = &raw["adjacency_matrix"]["filters"];
    let of = |place: usize| given[&matrix.filters[place].0].clone();
    let pairs = matrix.pairs().filter(|pair| matrix.key(*pair) == key);
    let queries: Vec<Value> = pairs
        .map(|(one, other)| {
            let both: Vec<Value> = std::iter::once(one).chain(other).map(of).collect();
            json!({"bool": {"filter": both}})
        })
        .collect();
    Some(json!({"bool": {"should": queries}}))
}

/// `body` searched over the cluster, with the request's query limited by `conditions` and every hit counted.
async fn search(
    scope: Scope<'_>,
    conditions: &[Value],
    mut body: Map<String, Value>,
) -> Result<Value, Response> {
    let (request, left) = (scope.request, scope.left);
    body.insert("query".to_owned(), scoped(request, conditions));
    // What the aggregations see of the matches, and with which scores.
    for key in ["min_score", "indices_boost"] {
        if let Some(value) = request.get(key) {
            body.insert(key.to_owned(), value.clone());
        }
    }
    body.insert("track_total_hits".to_owned(), json!(true));
    let raw = left.limit(Value::Object(body).to_string().into_bytes());
    let node = request::body(&raw).map_err(OpenSearchError::from)?;
    let parsed = request::search(node.as_ref(), None, None).map_err(OpenSearchError::from)?;
    let preference = scope.preference.clone();
    let found = Box::pin(answer(scope.nodes, scope.index, parsed, &raw, preference)).await?;
    let found = whole(found)?;
    left.stopped(found["timed_out"] == true);
    Ok(found)
}

/// The query of `request`, limited to the documents that match every one of `conditions`.
fn scoped(request: &Value, conditions: &[Value]) -> Value {
    let every = json!({"match_all": {}});
    let query = request.get("query").unwrap_or(&every);
    if conditions.is_empty() {
        query.clone()
    } else {
        json!({"bool": {"must": [query], "filter": conditions}})
    }
}

#[cfg(test)]
mod tests;
