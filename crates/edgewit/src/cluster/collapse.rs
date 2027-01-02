//! `collapse` over the nodes of a cluster (ADR 0092): each shard collapses its own documents and the coordinating
//! node keeps the best hit of each value. Then, as OpenSearch's expand phase does, it runs each `inner_hits` as a
//! search of the group over the cluster.

use std::sync::Arc;

use axum::response::Response;
use edgewit_core::{
    engine::Engine,
    restrict::Masked,
    search::{collapse::Collapse, request, showing},
};
use serde_json::{Map, Value, json};

use super::{
    Cluster,
    search::{answer, failed::whole, late::Left},
};
use crate::{error::OpenSearchError, preference::Preference, security::restrictions::Reader};

/// Fills each hit of `body` with its group's `inner_hits`, when `raw` collapses with some, for a user who sees fields through
/// `masks`.
///
/// # Errors
///
/// Those of the groups' searches.
pub async fn expand(
    (cluster, engine, reader): (&Arc<Cluster>, &Arc<Engine>, &Reader),
    (index, raw): (&str, &[u8]),
    (collapse, masks, left): (Option<Collapse>, &[Masked], &Left),
    body: &mut Value,
) -> Result<(), Response> {
    let Some(collapse) = collapse.filter(|collapse| !collapse.inner_hits.is_empty()) else {
        return Ok(());
    };
    let field = collapse.field.as_str();
    let raw: Value = serde_json::from_slice(raw).unwrap_or_else(|_| json!({}));
    let query = raw
        .get("query")
        .cloned()
        .unwrap_or_else(|| json!({"match_all": {}}));
    let query = match raw.get("post_filter") {
        Some(filter) => json!({"bool": {"must": [query], "filter": [filter]}}),
        None => query,
    };
    let options = inner_hits(&raw["collapse"]["inner_hits"], field);
    let Some(hits) = body["hits"]["hits"].as_array_mut() else {
        return Ok(());
    };
    for hit in hits {
        if left.over() {
            break;
        }
        let value = hit["fields"][field][0].clone();
        let mut inner = Map::new();
        for (name, options) in &options {
            let group = left.limit(group(options, &query, (field, &value), masks));
            let node = request::body(&group).map_err(OpenSearchError::from)?;
            let parsed =
                request::search(node.as_ref(), None, None).map_err(OpenSearchError::from)?;
            let found = whole(
                Box::pin(answer(
                    (cluster, engine, reader),
                    index,
                    parsed,
                    &group,
                    Preference::default(),
                ))
                .await?,
            )?;
            left.stopped(found["timed_out"] == true);
            let hits = &found["hits"];
            inner.insert(
                name.clone(),
                json!({"hits": {"total": hits["total"], "max_score": hits["max_score"], "hits": hits["hits"]}}),
            );
        }
        if let Value::Object(hit) = hit {
            hit.insert("inner_hits".to_owned(), Value::Object(inner));
        }
    }
    Ok(())
}

/// Each `inner_hits` of a `collapse` by name (the field's by default), with its options: `from`, `size` (3 by
/// default), `sort` and the rest.
fn inner_hits(given: &Value, field: &str) -> Vec<(String, Map<String, Value>)> {
    let items = match given {
        Value::Array(items) => items.clone(),
        Value::Object(_) => vec![given.clone()],
        _ => Vec::new(),
    };
    items
        .into_iter()
        .filter_map(|item| match item {
            Value::Object(mut options) => {
                let name = match options.remove("name") {
                    Some(Value::String(name)) => name,
                    _ => field.to_owned(),
                };
                options.entry("size").or_insert(json!(3));
                Some((name, options))
            }
            _ => None,
        })
        .collect()
}

/// The search body of the group of `value`, or of the documents without one for `null`: the request's query, filtered to the group, with `options`.
fn group(
    options: &Map<String, Value>,
    query: &Value,
    (field, value): (&str, &Value),
    masks: &[Masked],
) -> Vec<u8> {
    let mut body = options.clone();
    let group = if value.is_null() {
        json!({"bool": {"must_not": [{"exists": {"field": field}}]}})
    } else {
        showing::dsl(masks, field, value)
    };
    body.insert(
        "query".to_owned(),
        json!({"bool": {"must": [query], "filter": [group]}}),
    );
    Value::Object(body).to_string().into_bytes()
}

#[cfg(test)]
mod tests;
