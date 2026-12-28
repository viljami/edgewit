//! The ISM index APIs over the catalog (ADR 0016): `add`, `remove` and `explain`, with the index expressions and
//! answers of OpenSearch's index-management plugin.

use serde_json::{Map, Value, json};

use super::{
    change,
    filter::Filter,
    managed::{Managed, unmanaged},
    store::Changed,
};
use crate::{
    catalog::IndexMeta,
    engine::Engine,
    error::{ErrorKind, IndexError},
};

fn metas(engine: &Engine, names: &[String]) -> Vec<IndexMeta> {
    names
        .iter()
        .filter_map(|name| engine.catalog().get(name))
        .collect()
}

/// The `policy_id` of a request to put indices under a policy.
///
/// # Errors
///
/// 400 for a body without it.
pub fn policy_id(body: &[u8]) -> Result<String, IndexError> {
    let body: Value = serde_json::from_slice(body)
        .map_err(|err| IndexError::of(ErrorKind::JsonParseException, err.to_string()))?;
    let id = body.get("policy_id").and_then(Value::as_str);
    let id = id.ok_or_else(|| IndexError::illegal_argument("Missing policy_id"))?;
    Ok(id.to_owned())
}

/// `POST /_plugins/_ism/add/{index}` with the policy `policy_id`. A missing concrete index is no failure, as in
/// OpenSearch: nothing is updated.
///
/// # Errors
///
/// 404 `status_exception` for a missing policy, `i_o_exception`.
pub fn add(engine: &Engine, expr: &str, policy_id: &str) -> Result<Changed, IndexError> {
    let names = match engine.catalog().resolve(expr) {
        Ok(names) => names,
        Err(err) if err.kind == ErrorKind::IndexNotFoundException => Vec::new(),
        Err(err) => return Err(err),
    };
    engine.ism().add(&metas(engine, &names), policy_id)
}

/// The indices that `expr` names, for a request that needs one.
fn some(engine: &Engine, expr: &str) -> Result<Vec<IndexMeta>, IndexError> {
    let found = metas(engine, &engine.catalog().resolve(expr)?);
    if found.is_empty() {
        return Err(IndexError::validation("no documents to get"));
    }
    Ok(found)
}

/// `POST /_plugins/_ism/change_policy/{index}`.
///
/// # Errors
///
/// 404 `status_exception` for a missing policy, 404 `index_not_found_exception` for a missing concrete index, 400
/// `action_request_validation_exception` for a pattern without an index, `i_o_exception`.
pub fn change_policy(
    engine: &Engine,
    expr: &str,
    request: &change::Request,
) -> Result<Changed, IndexError> {
    engine.check_ism("[_plugins/_ism/change_policy]")?;
    let id = &request.change.policy_id;
    let indices = some(engine, expr)?;
    let (policy, _) = engine.ism().policy(id)?.ok_or_else(|| {
        let why = format!("Could not find policy={id}");
        IndexError::of(ErrorKind::StatusException, why)
    })?;
    let note = |managed: Option<&mut Managed>| request.note(&policy, managed);
    engine.ism().update(&indices, note)
}

/// `POST /_plugins/_ism/retry/{index}`: lets failed policies go on, from the start of `state` if one is given.
///
/// # Errors
///
/// 404 `index_not_found_exception` for a missing concrete index, 400 `action_request_validation_exception` for a
/// pattern without an index, `i_o_exception`.
pub fn retry(engine: &Engine, expr: &str, state: Option<&str>) -> Result<Changed, IndexError> {
    engine.check_ism("[_plugins/_ism/retry]")?;
    let retry = |managed: Option<&mut Managed>| change::retry(managed, state);
    engine.ism().update(&some(engine, expr)?, retry)
}

/// `POST /_plugins/_ism/remove/{index}`.
///
/// # Errors
///
/// 404 `index_not_found_exception` for a missing concrete index, `i_o_exception`.
pub fn remove(engine: &Engine, expr: &str) -> Result<Changed, IndexError> {
    let names = engine.catalog().resolve(expr)?;
    engine.ism().remove(&metas(engine, &names))
}

/// `GET /_plugins/_ism/explain[/{index}]`: every index `expr` names, managed or not; without `expr`, the managed
/// indices.
///
/// # Errors
///
/// OpenSearch's 400 `action_request_validation_exception` for a missing concrete index, `i_o_exception`.
pub fn explain(
    engine: &Engine,
    expr: Option<&str>,
    show_policy: bool,
    filter: &Filter,
) -> Result<Value, IndexError> {
    let names = match expr {
        Some(expr) => engine.catalog().resolve(expr).map_err(|err| {
            if err.kind == ErrorKind::IndexNotFoundException {
                IndexError::validation("no documents to get")
            } else {
                err
            }
        })?,
        None => engine
            .catalog()
            .list()
            .into_iter()
            .map(|meta| meta.name)
            .collect(),
    };
    let mut out = Map::new();
    let mut total = 0;
    for meta in metas(engine, &names) {
        match engine.ism().managed(&meta)? {
            Some(managed) if !filter.keeps(&managed.explain(&meta.name, false)) => {}
            Some(managed) if filter.asks_for(&managed.policy_id) => {
                total += 1;
                out.insert(meta.name.clone(), managed.explain(&meta.name, show_policy));
            }
            _ if expr.is_some() => {
                out.insert(meta.name.clone(), unmanaged());
            }
            _ => {}
        }
    }
    out.insert("total_managed_indices".to_owned(), json!(total));
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests;
