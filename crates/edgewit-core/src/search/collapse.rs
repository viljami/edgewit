//! Field collapsing (T-153, ADR 0017): one hit per value of a `keyword` or numeric field, the best by the request's
//! sort. The collector of the hits keeps the best one of each value ([`groups`]), so sorting, paging, aggregations and
//! `_source` work as in any search. The hits inside a group are a search of their own.
//! <https://docs.opensearch.org/3.10/search-plugins/collapse-search/>

use serde_json::{Map, Value, json};

use super::{
    Target, fetch_fields,
    query::{Bool, Query},
    request::{SearchRequest, unknown_key},
    showing::Showing,
};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{self, Field, Kind},
    restrict::mask::{self, Masked},
    stop, suggest,
};

/// The keys of a search body that the hits inside a group take.
const KEYS: &[&str] = &[
    "from",
    "size",
    "sort",
    "_source",
    "stored_fields",
    "highlight",
    "track_scores",
    "version",
    "seq_no_primary_term",
    "explain",
    "collapse",
];

/// `collapse`: the field, and the hits to show inside each group.
#[derive(Debug, Clone, PartialEq)]
pub struct Collapse {
    pub field: String,
    pub inner_hits: Vec<(String, SearchRequest)>,
}

fn unknown(field: &Field) -> IndexError {
    suggest::unknown_field("collapse", field)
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
    let Some(parts) = field.value.fields() else {
        return Err(unknown_key(field));
    };
    for part in parts {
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
                    collapse.inner_hits.push(inner_hits(item)?);
                }
            }
            _ => return Err(unknown(part)),
        }
    }
    Ok(collapse)
}

fn inner_hits(node: &json_tree::Node) -> Result<(String, SearchRequest), IndexError> {
    let mut name = None;
    let mut rest = Vec::new();
    for part in node.fields().unwrap_or_default() {
        match part.name.as_str() {
            "name" => name = part.value.as_str().map(str::to_owned),
            "fields" | "docvalue_fields" => {
                rest.push(fetch_fields::of_object(part).map_err(|error| {
                    let pos = error.place().unwrap_or(part.pos);
                    let what = "failed to parse field [inner_hits]";
                    IndexError::x_content(pos, "collapse", what, Some(error))
                })?);
            }
            key if KEYS.contains(&key) => rest.push(part.clone()),
            _ => {
                return Err(suggest::unknown_field("inner_hits", part));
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
    let name = name.ok_or_else(|| IndexError::illegal_argument("Field name cannot be null"))?;
    Ok((name, super::request::search(Some(&body), None, size)?))
}

/// The documents whose value of `field` is `value` as a user with `masks` sees it, or those without one for `null`.
fn group(masks: &[Masked], field: &str, value: &Value) -> Query {
    if let Value::String(value) = value
        && masks.iter().any(|masks| masks.0.masks(field))
    {
        return Query::Showing(Showing {
            field: field.to_owned(),
            value: value.clone(),
        });
    }
    let (field, boost) = (field.to_owned(), 1.0);
    if value.is_null() {
        return Query::Bool(Bool {
            must_not: vec![Query::Exists { field, boost }],
            boost,
            ..Bool::default()
        });
    }
    let value = value.clone();
    Query::Term {
        field,
        value,
        boost,
    }
}

/// Refuses what does not go together with a `collapse`.
///
/// # Errors
///
/// OpenSearch's `search_exception` on the index `first`.
pub fn check(first: &str, request: &SearchRequest) -> Result<(), IndexError> {
    let Some(collapse) = &request.collapse else {
        return Ok(());
    };
    let refused = |why| Err(IndexError::of(ErrorKind::SearchException, why).on_shard(first));
    if !request.rescore.is_empty() {
        return refused("cannot use `collapse` in conjunction with `rescore`");
    }
    let is_by_group = matches!(request.sort.as_slice(), [only] if only.field == collapse.field);
    if request.search_after.is_some() && !is_by_group {
        return refused(
            "collapse field and sort field must be the same when use `collapse` in conjunction with `search_after`",
        );
    }
    Ok(())
}

/// Adds the `inner_hits` of the group of each of `hits` to it.
///
/// # Errors
///
/// Those of the searches of the groups.
pub fn add_groups(
    targets: &[Target],
    request: &SearchRequest,
    hits: &mut [Value],
) -> Result<(), IndexError> {
    let Some(collapse) = &request.collapse else {
        return Ok(());
    };
    if collapse.inner_hits.is_empty() {
        return Ok(());
    }
    let query = request.hits_query();
    let masks = mask::of(targets.iter().map(|(meta, _)| meta));
    for hit in hits.iter_mut().filter_map(Value::as_object_mut) {
        if stop::shown() {
            break;
        }
        let shown = hit
            .get("fields")
            .and_then(|fields| fields.get(&collapse.field));
        let value = shown.map_or(Value::Null, |values| values[0].clone());
        let mut inner = match hit.remove("inner_hits") {
            Some(Value::Object(inner)) => inner,
            _ => Map::new(),
        };
        for (name, options) in &collapse.inner_hits {
            let group = SearchRequest {
                query: Query::Bool(Bool {
                    must: vec![query.clone().into_owned()],
                    filter: vec![group(&masks, &collapse.field, &value)],
                    boost: 1.0,
                    ..Bool::default()
                }),
                // An alias or a role hides documents from the group as from the request.
                filters: request.filters.clone(),
                narrow: request.narrow.of_group(),
                ..options.clone()
            };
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
        hit.insert("inner_hits".to_owned(), Value::Object(inner));
    }
    Ok(())
}

pub mod groups;

#[cfg(test)]
mod tests;
