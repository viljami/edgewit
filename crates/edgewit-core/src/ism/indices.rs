//! The ISM index APIs over the catalog (ADR 0016): `add`, `remove` and `explain`, with the index expressions and
//! answers of OpenSearch's index-management plugin.

use serde_json::{Map, Value, json};

use super::{managed::unmanaged, store::Changed};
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

/// `POST /_plugins/_ism/add/{index}` with body `{"policy_id": ...}`. A missing concrete index is no failure, as in
/// OpenSearch: nothing is updated.
///
/// # Errors
///
/// 400 for a body without `policy_id`, 404 `status_exception` for a missing policy, `i_o_exception`.
pub fn add(engine: &Engine, expr: &str, body: &[u8]) -> Result<Changed, IndexError> {
    let body: Value = serde_json::from_slice(body)
        .map_err(|err| IndexError::of(ErrorKind::JsonParseException, err.to_string()))?;
    let policy_id = body
        .get("policy_id")
        .and_then(Value::as_str)
        .ok_or_else(|| IndexError::illegal_argument("Missing policy_id"))?;
    let names = match engine.catalog().resolve(expr) {
        Ok(names) => names,
        Err(err) if err.kind == ErrorKind::IndexNotFoundException => Vec::new(),
        Err(err) => return Err(err),
    };
    engine.ism().add(&metas(engine, &names), policy_id)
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
            Some(managed) => {
                total += 1;
                out.insert(meta.name.clone(), managed.explain(&meta.name, show_policy));
            }
            None if expr.is_some() => {
                out.insert(meta.name.clone(), unmanaged());
            }
            None => {}
        }
    }
    out.insert("total_managed_indices".to_owned(), json!(total));
    Ok(Value::Object(out))
}
