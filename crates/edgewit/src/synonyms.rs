//! Synonyms sets (ADR 0161), which only Edgewit has: `PUT|GET|DELETE /_synonyms/{set}`, `GET /_synonyms` and
//! `PUT|GET|DELETE /_synonyms/{set}/{rule}`.

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{catalog::Changed, engine::Engine, error::IndexError, synonyms::Rule};
use serde_json::{Map, Value, json};

use crate::{error::OpenSearchError, indices::blocking, params, render};

const CHANGE_PARAMS: &[&str] = &["timeout", "cluster_manager_timeout", "master_timeout"];
const GET_PARAMS: &[&str] = &["cluster_manager_timeout", "master_timeout"];
const LIST_PARAMS: &[&str] = &["from", "size", "cluster_manager_timeout", "master_timeout"];

/// How many sets or rules a list shows when the request does not say.
const PAGE: usize = 10;

type Params = Query<Vec<(String, String)>>;

/// Handles `PUT /_synonyms/{set}`: creates the set or replaces all its rules.
///
/// # Errors
///
/// 400 for a body that is no list of rules, and for rules that an index with the set cannot use.
#[utoipa::path(
    put,
    path = "/_synonyms/{set}",
    params(("set" = String, Path, description = "The set's name.")),
    responses((status = 200, description = "`result`: `created` or `updated`, and `reloaded_indices`: those that use the set."))
)]
pub async fn put(
    State(engine): State<Arc<Engine>>,
    Path(set): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, CHANGE_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let rules = rules(&body).map_err(OpenSearchError::from)?;
    let changed = blocking(move || {
        let catalog = engine.catalog();
        catalog.change_synonyms(&set, |sets| sets.put(&set, rules))
    })
    .await?;
    Ok(render::json(&written(&changed), pretty))
}

/// Handles `GET /_synonyms/{set}`: the rules of the set, `from` and `size` of them.
///
/// # Errors
///
/// 404 `resource_not_found_exception` without such a set.
#[utoipa::path(
    get,
    path = "/_synonyms/{set}",
    params(("set" = String, Path, description = "The set's name.")),
    responses((status = 200, description = "`count`: how many rules it has, and `synonyms_set`: the rules asked for."))
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    Path(set): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, LIST_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let (from, size) = page(&query)?;
    let sets = engine.catalog().synonyms();
    let rules = sets.get(&set).map_err(OpenSearchError::from)?;
    let shown: Vec<&Rule> = rules.iter().skip(from).take(size).collect();
    Ok(render::json(
        &json!({"count": rules.len(), "synonyms_set": shown}),
        pretty,
    ))
}

/// Handles `GET /_synonyms`: the sets by name, `from` and `size` of them.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_synonyms",
    responses((status = 200, description = "`count`: how many sets there are, and `results`: the name and the number of rules of each."))
)]
pub async fn get_all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, LIST_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let (from, size) = page(&query)?;
    let sets = engine.catalog().synonyms();
    let shown: Vec<Value> = sets
        .iter()
        .skip(from)
        .take(size)
        .map(|(name, rules)| json!({"synonyms_set": name, "count": rules.len()}))
        .collect();
    Ok(render::json(
        &json!({"count": sets.iter().count(), "results": shown}),
        pretty,
    ))
}

/// Handles `DELETE /_synonyms/{set}`.
///
/// # Errors
///
/// 400 while an index uses the set, 404 `resource_not_found_exception` without it.
#[utoipa::path(
    delete,
    path = "/_synonyms/{set}",
    params(("set" = String, Path, description = "The set's name.")),
    responses((status = 200, description = "The set was deleted."))
)]
pub async fn delete(
    State(engine): State<Arc<Engine>>,
    Path(set): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, CHANGE_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    blocking(move || {
        let catalog = engine.catalog();
        catalog.change_synonyms(&set, |sets| sets.delete(&set))
    })
    .await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `PUT /_synonyms/{set}/{rule}`: adds the rule to the set or replaces it.
///
/// # Errors
///
/// 404 `resource_not_found_exception` without the set, and those of [`put`].
#[utoipa::path(
    put,
    path = "/_synonyms/{set}/{rule}",
    params(
        ("set" = String, Path, description = "The set's name."),
        ("rule" = String, Path, description = "The rule's id.")
    ),
    responses((status = 200, description = "`result`: `created` or `updated`, and `reloaded_indices`: those that use the set."))
)]
pub async fn put_rule(
    State(engine): State<Arc<Engine>>,
    Path((set, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, CHANGE_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let rule = rule(&body, &id).map_err(OpenSearchError::from)?;
    let changed = blocking(move || {
        let catalog = engine.catalog();
        catalog.change_synonyms(&set, |sets| sets.put_rule(&set, rule))
    })
    .await?;
    Ok(render::json(&written(&changed), pretty))
}

/// Handles `GET /_synonyms/{set}/{rule}`.
///
/// # Errors
///
/// 404 `resource_not_found_exception` without such a set or rule.
#[utoipa::path(
    get,
    path = "/_synonyms/{set}/{rule}",
    params(
        ("set" = String, Path, description = "The set's name."),
        ("rule" = String, Path, description = "The rule's id.")
    ),
    responses((status = 200, description = "The rule: its `id` and `synonyms`."))
)]
pub async fn get_rule(
    State(engine): State<Arc<Engine>>,
    Path((set, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, GET_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let sets = engine.catalog().synonyms();
    let rule = sets.rule(&set, &id).map_err(OpenSearchError::from)?;
    Ok(render::json(&json!(rule), pretty))
}

/// Handles `DELETE /_synonyms/{set}/{rule}`.
///
/// # Errors
///
/// 404 `resource_not_found_exception` without such a set or rule.
#[utoipa::path(
    delete,
    path = "/_synonyms/{set}/{rule}",
    params(
        ("set" = String, Path, description = "The set's name."),
        ("rule" = String, Path, description = "The rule's id.")
    ),
    responses((status = 200, description = "`result`: `deleted`, and `reloaded_indices`: those that use the set."))
)]
pub async fn delete_rule(
    State(engine): State<Arc<Engine>>,
    Path((set, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, CHANGE_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let changed = blocking(move || {
        let catalog = engine.catalog();
        catalog.change_synonyms(&set, |sets| sets.delete_rule(&set, &id))
    })
    .await?;
    Ok(render::json(
        &json!({"result": "deleted", "reloaded_indices": changed.indices}),
        pretty,
    ))
}

/// The answer to a write, whose result is whether what it wrote is new.
fn written(changed: &Changed<bool>) -> Value {
    let result = if changed.result { "created" } else { "updated" };
    json!({"result": result, "reloaded_indices": changed.indices})
}

/// The rules in `{"synonyms_set": [{"id": …, "synonyms": …}]}`; one without an id gets a new one.
fn rules(body: &[u8]) -> Result<Vec<Rule>, IndexError> {
    let mut body = object(body)?;
    let Some(Value::Array(rules)) = body.remove("synonyms_set") else {
        return Err(IndexError::parse(
            "[synonyms_set] must be a list of rules, such as {\"id\": \"tv\", \"synonyms\": \"tv, television\"}",
        ));
    };
    only(&body, "synonyms_set")?;
    rules
        .into_iter()
        .map(|rule| {
            let Value::Object(mut rule) = rule else {
                return Err(IndexError::parse(
                    "a rule of [synonyms_set] must be an object with [synonyms]",
                ));
            };
            let id = match rule.remove("id") {
                None => edgewit_core::id::generate()?,
                Some(Value::String(id)) => id,
                Some(_) => {
                    return Err(IndexError::parse("[id] of a rule must be a string"));
                }
            };
            read(rule, &id)
        })
        .collect()
}

/// The rule in `{"synonyms": …}`.
fn rule(body: &[u8], id: &str) -> Result<Rule, IndexError> {
    read(object(body)?, id)
}

fn read(mut rule: Map<String, Value>, id: &str) -> Result<Rule, IndexError> {
    let Some(Value::String(synonyms)) = rule.remove("synonyms") else {
        return Err(IndexError::parse(format!(
            "[synonyms] of the rule [{id}] must be a string, such as \"tv, television\""
        )));
    };
    only(&rule, "synonyms")?;
    Rule::new(id, &synonyms)
}

/// Refuses what is left of an object after `known` was taken out.
fn only(rest: &Map<String, Value>, known: &str) -> Result<(), IndexError> {
    match rest.keys().next() {
        Some(key) => Err(IndexError::parse(format!(
            "unknown key [{key}] beside [{known}]"
        ))),
        None => Ok(()),
    }
}

fn object(body: &[u8]) -> Result<Map<String, Value>, IndexError> {
    match serde_json::from_slice(body) {
        Ok(Value::Object(object)) => Ok(object),
        Ok(_) => Err(IndexError::parse("request body must be a JSON object")),
        Err(err) => Err(IndexError::parse(format!(
            "failed to parse the request body: {err}"
        ))),
    }
}

/// `from` and `size`.
fn page(query: &[(String, String)]) -> Result<(usize, usize), OpenSearchError> {
    let read = |name: &str, default: usize| {
        params::last(query, name).map_or(Ok(default), |value| {
            value.parse().map_err(|_| {
                IndexError::illegal_argument(format!(
                    "[{name}] must be a number from 0 up, got [{value}]"
                ))
            })
        })
    };
    Ok((read("from", 0)?, read("size", PAGE)?))
}
