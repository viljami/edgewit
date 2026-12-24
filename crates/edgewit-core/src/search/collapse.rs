//! Field collapsing (T-153, ADR 0017): one hit per value of a `keyword` or numeric field, the best by the request's
//! sort. Edgewit finds the values with a `terms` aggregation, each value's best document with a search of size one,
//! and then answers the request over those documents, so sorting, paging and `_source` work as in `_search`.
//! <https://docs.opensearch.org/3.10/search-plugins/collapse-search/>

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::{
    SearchResult, Target,
    partial::Matched,
    query::{Bool, Query},
    request::SearchRequest,
};
use crate::{
    aggs,
    error::{ErrorKind, IndexError},
    fields,
    json_tree::{self, Field, Kind},
    mapping::FieldType,
    stop,
};

/// The most values a collapse keeps, OpenSearch's `search.max_buckets`.
const MAX_GROUPS: usize = 65_535;

/// `collapse`: the field, and the hits to show inside each group.
#[derive(Debug, Clone, PartialEq)]
pub struct Collapse {
    pub field: String,
    pub inner_hits: Vec<(String, SearchRequest)>,
}

fn unknown(field: &Field) -> IndexError {
    IndexError::x_content(
        field.pos,
        "collapse",
        &format!("unknown field [{}]", field.name),
        None,
    )
}

/// Parses the body's `collapse`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown key, and those of a search body in `inner_hits`.
pub fn parse(field: &Field) -> Result<Collapse, IndexError> {
    let mut collapse = Collapse {
        field: String::new(),
        inner_hits: Vec::new(),
    };
    for part in field.value.fields().unwrap_or_default() {
        match part.name.as_str() {
            "field" => part
                .value
                .as_str()
                .unwrap_or_default()
                .clone_into(&mut collapse.field),
            "max_concurrent_group_searches" => {}
            "inner_hits" => {
                let items = match &part.value.kind {
                    Kind::Array(items) => items.iter().collect(),
                    _ => vec![&part.value],
                };
                for item in items {
                    collapse.inner_hits.push(inner_hits(item, &collapse.field)?);
                }
            }
            _ => return Err(unknown(part)),
        }
    }
    Ok(collapse)
}

fn inner_hits(node: &json_tree::Node, field: &str) -> Result<(String, SearchRequest), IndexError> {
    let mut name = field.to_owned();
    let mut rest = Vec::new();
    for part in node.fields().unwrap_or_default() {
        match part.name.as_str() {
            "name" => part
                .value
                .as_str()
                .unwrap_or_default()
                .clone_into(&mut name),
            "from" | "size" | "sort" | "_source" => rest.push(part.clone()),
            _ => {
                return Err(IndexError::x_content(
                    part.pos,
                    "inner_hits",
                    &format!("unknown field [{}]", part.name),
                    None,
                ));
            }
        }
    }
    let body = json_tree::Node {
        kind: Kind::Object(rest),
        ..node.clone()
    };
    let size = node
        .fields()
        .unwrap_or_default()
        .iter()
        .all(|part| part.name != "size")
        .then_some(3);
    Ok((name, super::request::search(Some(&body), None, size)?))
}

fn with_filter(query: &Query, filter: Query) -> Query {
    Query::Bool(Bool {
        must: vec![query.clone()],
        filter: vec![filter],
        boost: 1.0,
        ..Bool::default()
    })
}

fn sub(request: &SearchRequest, query: Query) -> SearchRequest {
    let mut sub = SearchRequest {
        query,
        collapse: None,
        aggs: None,
        suggest: None,
        profile: super::profile::Profile::No,
        ..request.clone()
    };
    // Its `post_filter` is in the query already, and the groups alone stop at its `terminate_after`.
    sub.narrow.post_filter = None;
    sub.narrow.terminate_after = None;
    sub
}

/// Runs `request`, collapsed on `collapse.field`, on `targets`.
///
/// # Errors
///
/// `search_phase_execution_exception` wrapping OpenSearch's reason for a field that is not mapped, or not a
/// `keyword` or numeric field; those of the searches.
pub fn search(
    targets: &[Target],
    request: &SearchRequest,
    collapse: &Collapse,
) -> Result<SearchResult, IndexError> {
    let field = &collapse.field;
    let ((total, stopped), heads) = heads(targets, request, collapse)?;
    let mut result = super::search(targets, &narrowed(targets, request, &heads))?;
    result.total = total;
    result.terminated_early = stopped;
    for hit in &mut result.hits {
        if stop::shown() {
            break;
        }
        let key = (text(&hit["_index"]), text(&hit["_id"]));
        let Some(value) = heads.get(&key).cloned() else {
            continue;
        };
        let Value::Object(object) = hit else {
            continue;
        };
        let mut shown = Map::new();
        shown.insert(field.clone(), json!([value]));
        object.insert("fields".to_owned(), Value::Object(shown));
        if !collapse.inner_hits.is_empty() {
            let inner = inner_hits_of(targets, request, collapse, &value)?;
            object.insert("inner_hits".to_owned(), Value::Object(inner));
        }
    }
    Ok(result)
}

/// The query phase of a collapsed search on each of `targets` alone, for a search over the nodes of a cluster (ADR
/// 0092): each shard's best document of each of its values, with the value in `fields`, and the shard's total. The
/// coordinating node keeps the best hit of each value over all shards; `inner_hits` are its own searches.
///
/// # Errors
///
/// Those of [`search`].
pub fn shard_phase(
    targets: &[Target],
    request: &SearchRequest,
    collapse: &Collapse,
) -> Result<Vec<super::partial::ShardPartial>, IndexError> {
    let mut partials = Vec::new();
    for (place, target) in targets.iter().enumerate() {
        if place > 0 && stop::now() {
            partials.push(super::partial::ShardPartial::unread(&target.0, &target.1));
            continue;
        }
        let one = std::slice::from_ref(target);
        let ((total, stopped), heads) = heads(one, request, collapse)?;
        let (found, _) = super::partial::shard_phase(one, &narrowed(one, request, &heads))?;
        for mut partial in found {
            partial.total = Matched {
                count: total.map_or(0, |(value, _)| value),
                stopped: stopped == Some(true),
            };
            for hit in &mut partial.hits {
                let mut rendered: Value =
                    serde_json::from_str(&hit.rendered).unwrap_or(Value::Null);
                let key = (text(&rendered["_index"]), text(&rendered["_id"]));
                if let (Some(value), Value::Object(object)) = (heads.get(&key), &mut rendered) {
                    object.insert("fields".to_owned(), json!({ &collapse.field: [value] }));
                }
                hit.rendered = rendered.to_string();
            }
            partials.push(partial);
        }
    }
    Ok(partials)
}

/// `request` over the best documents `heads` names, without collapsing, aggregations or suggestions.
fn narrowed(targets: &[Target], request: &SearchRequest, heads: &Heads) -> SearchRequest {
    let mut narrowed = sub(request, request.hits_query().into_owned());
    narrowed.explain = request.explain.part_of(request);
    for (meta, _) in targets {
        // Other indices may hold a document with the same id.
        let ids = Query::Ids {
            values: heads
                .keys()
                .filter(|(index, _)| *index == meta.name)
                .map(|(_, id)| id.clone())
                .collect(),
            boost: 1.0,
        };
        let filter = match request.filters.get(&meta.name) {
            Some(filter) => with_filter(filter, ids),
            None => ids,
        };
        narrowed.filters.insert(meta.name.clone(), filter);
    }
    narrowed
}

/// The total, and whether a shard stopped at `terminate_after` when the request has one.
type Counted = (Option<(u64, bool)>, Option<bool>);

/// The best document of each value, by index and id.
type Heads = BTreeMap<(String, String), Value>;

/// The request's total, and the best document of each value of `collapse.field` on `targets`.
fn heads(
    targets: &[Target],
    request: &SearchRequest,
    collapse: &Collapse,
) -> Result<(Counted, Heads), IndexError> {
    let field = &collapse.field;
    if let (Some((meta, _)), false) = (targets.first(), request.rescore.is_empty()) {
        return Err(IndexError::of(
            ErrorKind::SearchException,
            "cannot use `collapse` in conjunction with `rescore`",
        )
        .on_shard(&meta.name));
    }
    check_field(targets, field)?;
    if request.search_after.is_some() {
        return Err(IndexError::illegal_argument(
            "collapse field and sort field must be the same when use `collapse` in conjunction with `search_after`",
        ));
    }
    // Every value, and the request's total.
    let body = json_tree::parse(
        &json!({"aggs": {"g": {"terms": {"field": field, "size": MAX_GROUPS}}}}).to_string(),
    )
    .map_err(IndexError::illegal_argument)?;
    let terms = body
        .fields()
        .and_then(<[Field]>::first)
        .map(aggs::parse)
        .transpose()?;
    let limit = request.narrow.terminate_after;
    let mut groups = SearchRequest {
        // Without hits, the total would be that of every match.
        size: u64::from(limit.is_some()),
        from: 0,
        aggs: terms,
        ..sub(request, request.hits_query().into_owned())
    };
    groups.narrow.terminate_after = limit;
    let grouped = super::search(targets, &groups)?;
    let values: Vec<Value> = grouped
        .aggregations
        .as_ref()
        .and_then(|aggs| aggs.get("g"))
        .and_then(|g| g.get("buckets"))
        .and_then(Value::as_array)
        .map(|buckets| {
            buckets
                .iter()
                .filter_map(|bucket| bucket.get("key").cloned())
                .collect()
        })
        .unwrap_or_default();
    // Each value's best document.
    let mut heads: BTreeMap<(String, String), Value> = BTreeMap::new();
    for value in &values {
        if stop::shown() {
            break;
        }
        let term = Query::Term {
            field: field.clone(),
            value: value.clone(),
            boost: 1.0,
        };
        let best = SearchRequest {
            from: 0,
            size: 1,
            ..sub(request, with_filter(&request.hits_query(), term))
        };
        if let Some(hit) = super::search(targets, &best)?.hits.first() {
            heads.insert((text(&hit["_index"]), text(&hit["_id"])), value.clone());
        }
    }
    let stopped = limit.and(grouped.terminated_early);
    Ok(((grouped.total, stopped), heads))
}

/// Refuses a collapse on a field a target does not map as a `keyword` or a number, with OpenSearch's reasons.
fn check_field(targets: &[Target], field: &str) -> Result<(), IndexError> {
    for (meta, _) in targets {
        match fields::lookup(&meta.mappings, field) {
            None => {
                return Err(IndexError::illegal_argument(format!(
                    "no mapping found for `{field}` in order to collapse on"
                ))
                .on_shard(&meta.name));
            }
            Some(kind)
                if fields::is_reserved(field)
                    || meta.mappings.is_joined(field)
                    || matches!(
                        kind,
                        FieldType::Text(_)
                            | FieldType::Object(_)
                            | FieldType::Completion(_)
                            | FieldType::Binary(_)
                            | FieldType::RankFeature
                            | FieldType::RankFeatures
                            | FieldType::Percolator
                            | FieldType::Knn(_)
                            | FieldType::DateNanos(_)
                            | FieldType::GeoPoint
                            | FieldType::GeoShape(_)
                            | FieldType::Range(_)
                    ) =>
            {
                return Err(IndexError::illegal_argument(format!(
                    "unknown type for collapse field `{field}`, only keywords and numbers are accepted"
                ))
                .on_shard(&meta.name));
            }
            Some(_) if !meta.mappings.has_doc_values(&meta.mappings.target(field)) => {
                return Err(IndexError::illegal_argument(format!(
                    "cannot collapse on field `{field}` without `doc_values`"
                ))
                .on_shard(&meta.name));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// The `inner_hits` of the group of `value`.
fn inner_hits_of(
    targets: &[Target],
    request: &SearchRequest,
    collapse: &Collapse,
    value: &Value,
) -> Result<Map<String, Value>, IndexError> {
    let mut inner = Map::new();
    for (name, options) in &collapse.inner_hits {
        let term = Query::Term {
            field: collapse.field.clone(),
            value: value.clone(),
            boost: 1.0,
        };
        let mut group = sub(options, with_filter(&request.hits_query(), term));
        // An alias or a role hides documents from the group as from the request.
        group.filters.clone_from(&request.filters);
        group.narrow.boosts.clone_from(&request.narrow.boosts);
        let found = super::search(targets, &group)?;
        inner.insert(
            name.clone(),
            json!({"hits": {
                "total": found.total.map(|(value, _)| json!({"value": value, "relation": "eq"})),
                "max_score": found.max_score.unwrap_or(Value::Null),
                "hits": found.hits,
            }}),
        );
    }
    Ok(inner)
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests;
