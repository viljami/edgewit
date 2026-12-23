//! `top_hits` and `filters` aggregations over the nodes of a cluster (ADR 0093). The shards never run them
//! ([`edgewit_core::aggs::top_hits::strip`]); once the buckets are reduced, the coordinating node runs each as a
//! search over the cluster, as one node does over its shards: the request's query, limited to the bucket by its key
//! ([`edgewit_core::aggs::top_hits::condition_dsl`]).

use std::sync::Arc;

use axum::response::Response;
use edgewit_core::{
    aggs::{
        filters::Filters,
        request::{Agg, AggKind},
        top_hits::{condition_dsl, has_deferred, keep_first},
    },
    engine::Engine,
    search::request,
};
use serde_json::{Map, Value, json};

use super::{
    Cluster,
    search::{answer, failed::whole, late::Left},
};
use crate::{error::OpenSearchError, preference::Preference, security::restrictions::Reader};

/// What every search of one request shares: the cluster, the index pattern, the request and
/// the time left.
type Scope<'a> = (
    (&'a Arc<Cluster>, &'a Arc<Engine>, &'a Reader),
    &'a str,
    &'a Value,
    &'a Left,
);

/// Adds each `top_hits` and `filters` of `aggs` to the `aggregations` of `body`, the reduced answer of `raw`.
///
/// # Errors
///
/// Those of the searches.
pub async fn fill(
    context: (&Arc<Cluster>, &Arc<Engine>, &Reader),
    (index, raw): (&str, &[u8]),
    (aggs, left): (Option<Vec<Agg>>, &Left),
    body: &mut Value,
) -> Result<(), Response> {
    let Some(aggs) = aggs.filter(|aggs| has_deferred(aggs)) else {
        return Ok(());
    };
    let raw: Value = serde_json::from_slice(raw).unwrap_or_else(|_| json!({}));
    let Some(Value::Object(rendered)) = body.get_mut("aggregations") else {
        return Ok(());
    };
    let scope = (context, index, &raw, left);
    level(scope, &[], &aggs, subs(&raw), rendered).await
}

/// The sub-aggregations of a request body or of an aggregation, by name.
fn subs(raw: &Value) -> &Map<String, Value> {
    static NONE: std::sync::LazyLock<Map<String, Value>> = std::sync::LazyLock::new(Map::new);
    raw.get("aggs")
        .or_else(|| raw.get("aggregations"))
        .and_then(Value::as_object)
        .unwrap_or(&NONE)
}

/// Fills one level of aggregations, `conditions` being the buckets' queries above it.
async fn level(
    scope: Scope<'_>,
    conditions: &[Value],
    aggs: &[Agg],
    raws: &Map<String, Value>,
    rendered: &mut Map<String, Value>,
) -> Result<(), Response> {
    for agg in aggs {
        let raw = raws.get(&agg.name).unwrap_or(&Value::Null);
        match &agg.kind {
            AggKind::TopHits(_) => {
                let shown = top_hits(scope, conditions, &raw["top_hits"]).await?;
                rendered.insert(agg.name.clone(), shown);
            }
            AggKind::Filters(spec) => {
                let shown = filters(scope, conditions, spec, raw).await?;
                rendered.insert(agg.name.clone(), shown);
            }
            _ if has_deferred(&agg.subs) => {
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
                    if scope.3.over() {
                        break;
                    }
                    filled += 1;
                    let Some(condition) = condition_dsl(agg, bucket) else {
                        continue;
                    };
                    let mut inner = conditions.to_vec();
                    inner.push(condition);
                    if let Value::Object(bucket) = bucket {
                        Box::pin(level(scope, &inner, &agg.subs, subs(raw), bucket)).await?;
                    }
                }
                keep_first(rendered.get_mut(&agg.name), filled);
            }
            _ => {}
        }
    }
    Ok(())
}

/// A `top_hits`: a search of the bucket's documents with the aggregation's options (3 hits by default).
async fn top_hits(
    scope: Scope<'_>,
    conditions: &[Value],
    options: &Value,
) -> Result<Value, Response> {
    let mut body = options.as_object().cloned().unwrap_or_default();
    body.entry("size").or_insert(json!(3));
    let found = search(scope, conditions, body).await?;
    let hits = &found["hits"];
    Ok(
        json!({"hits": {"total": hits["total"], "max_score": hits["max_score"], "hits": hits["hits"]}}),
    )
}

/// A `filters`: each bucket counted, and its sub-aggregations run, by a search of its documents.
async fn filters(
    scope: Scope<'_>,
    conditions: &[Value],
    spec: &Filters,
    raw: &Value,
) -> Result<Value, Response> {
    let given = &raw["filters"]["filters"];
    let query = |key: &str| match given {
        Value::Array(items) => key
            .parse()
            .ok()
            .and_then(|at: usize| items.get(at))
            .cloned(),
        _ => given.get(key).cloned(),
    };
    let mut buckets: Vec<(String, Value)> = Vec::new();
    let all: Vec<Value> = spec
        .filters
        .iter()
        .filter_map(|(key, _)| query(key))
        .collect();
    let mut wanted: Vec<(String, Value)> = spec
        .filters
        .iter()
        .filter_map(|(key, _)| Some((key.clone(), query(key)?)))
        .collect();
    if let Some(key) = &spec.other {
        wanted.push((key.clone(), json!({"bool": {"must_not": all}})));
    }
    for (key, filter) in wanted {
        let mut inner = conditions.to_vec();
        inner.push(filter);
        let mut body = Map::new();
        body.insert("size".to_owned(), json!(0));
        if !subs(raw).is_empty() {
            body.insert("aggs".to_owned(), Value::Object(subs(raw).clone()));
        }
        let found = search(scope, &inner, body).await?;
        let mut bucket = Map::new();
        bucket.insert(
            "doc_count".to_owned(),
            found["hits"]["total"]["value"].clone(),
        );
        if let Some(Value::Object(aggs)) = found.get("aggregations") {
            bucket.extend(aggs.clone());
        }
        buckets.push((key, Value::Object(bucket)));
    }
    let shown = if spec.keyed {
        Value::Object(buckets.into_iter().collect())
    } else {
        Value::Array(buckets.into_iter().map(|(_, bucket)| bucket).collect())
    };
    Ok(json!({"buckets": shown}))
}

/// `body` searched over the cluster, with the request's query limited by `conditions` and every hit counted.
async fn search(
    (context, index, request, left): Scope<'_>,
    conditions: &[Value],
    mut body: Map<String, Value>,
) -> Result<Value, Response> {
    let every = json!({"match_all": {}});
    let query = request.get("query").unwrap_or(&every);
    body.insert("query".to_owned(), scoped(query, conditions));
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
    let preference = Preference::default();
    let found = whole(Box::pin(answer(context, index, parsed, &raw, None, preference)).await?)?;
    left.stopped(found["timed_out"] == true);
    Ok(found)
}

/// `query`, limited to the documents that match every one of `conditions`.
fn scoped(query: &Value, conditions: &[Value]) -> Value {
    if conditions.is_empty() {
        query.clone()
    } else {
        json!({"bool": {"must": [query], "filter": conditions}})
    }
}

#[cfg(test)]
mod tests;
