//! `POST _plugins/_ism/simulate` (ADR 0307): what a policy would do next with indices, without doing it.

use serde_json::{Map, Value, json};

use super::{TRANSITION, facts::Facts, next_action};
use crate::{
    catalog::IndexMeta,
    engine::Engine,
    error::{ErrorKind, IndexError},
    ism::{
        Policy, Transition,
        change::{fields, tree},
        parse::misplaced,
    },
    json_tree::Kind,
    search::params::text,
};

/// What a request asks: a stored policy or the one in it, on indices.
#[derive(Debug)]
pub struct Request {
    pub policy_id: Option<String>,
    pub policy: Option<Policy>,
    indices: Vec<String>,
}

impl Request {
    /// Parses the body of a request at `now_ms`.
    ///
    /// # Errors
    ///
    /// OpenSearch's error for a missing body, for a refused policy, and unless there is exactly one policy and an index.
    pub fn parse(body: &[u8], now_ms: i64) -> Result<Self, IndexError> {
        if body.iter().all(u8::is_ascii_whitespace) {
            return Err(IndexError::parse("request body is required"));
        }
        let (mut policy_id, mut policy, mut indices) = (None, None, Vec::new());
        for field in fields(&tree(body)?)? {
            let value = &field.value;
            match field.name.as_str() {
                "policy_id" => policy_id = Some(text(value)?),
                "policy" => policy = Some(Policy::read("", value, now_ms)?),
                "indices" => {
                    let Kind::Array(names) = &value.kind else {
                        return Err(misplaced("START_ARRAY", value));
                    };
                    let names = names.iter().map(text);
                    indices = names.collect::<Result<_, _>>()?;
                }
                // As in OpenSearch.
                _ => {}
            }
        }
        let mut wrong = Vec::new();
        if indices.is_empty() {
            wrong.push("indices cannot be empty".to_owned());
        }
        match (&policy_id, &policy) {
            (None, None) => wrong.push("either policy_id or policy must be provided".to_owned()),
            (Some(_), Some(_)) => {
                wrong.push("only one of policy_id or policy can be provided, not both".to_owned());
            }
            _ => {}
        }
        if wrong.is_empty() {
            Ok(Self {
                policy_id,
                policy,
                indices,
            })
        } else {
            Err(IndexError::validations(&wrong))
        }
    }

    /// The names of the indices; only patterns are looked up.
    fn names(&self, engine: &Engine) -> Result<Vec<String>, IndexError> {
        let mut names = Vec::new();
        for name in &self.indices {
            let found = if name.contains(['*', '?']) {
                engine.catalog().resolve(name)?
            } else {
                vec![name.clone()]
            };
            for name in found {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        Ok(names)
    }
}

/// Answers `request` at `now_ms`.
///
/// # Errors
///
/// 404 `status_exception` for a missing policy, `index_closed_exception` when the documents of a closed index are to be
/// counted, `i_o_exception`.
pub fn simulate(engine: &Engine, request: &Request, now_ms: i64) -> Result<Value, IndexError> {
    let stored = match &request.policy_id {
        Some(id) => {
            let (policy, _) = engine.ism().policy(id)?.ok_or_else(|| {
                let why = format!("Policy '{id}' not found");
                IndexError::of(ErrorKind::StatusException, why)
            })?;
            Some(policy)
        }
        None => None,
    };
    let Some(policy) = stored.as_ref().or(request.policy.as_ref()) else {
        return Ok(Value::Null);
    };
    let mut results = Vec::new();
    for name in request.names(engine)? {
        results.push(match engine.catalog().get(&name) {
            Some(meta) => one(engine, &meta, policy, now_ms)?,
            None => json!({
                "index_name": name, "index_uuid": null, "policy_id": policy.id, "is_managed": false,
                "error": format!("Index '{name}' not found in cluster")
            }),
        });
    }
    Ok(json!({"simulate_results": results}))
}

fn one(
    engine: &Engine,
    meta: &IndexMeta,
    policy: &Policy,
    now_ms: i64,
) -> Result<Value, IndexError> {
    let managed = engine.ism().managed(meta)?;
    let managed = managed.filter(|managed| managed.state.is_some());
    let mut shown = json!({
        "index_name": meta.name, "index_uuid": meta.uuid, "policy_id": policy.id, "is_managed": managed.is_some()
    });
    let managed = managed.unwrap_or_default();
    let state = managed.state.as_ref();
    let name = state.map_or(&policy.default_state, |state| &state.name);
    let Some(state) = policy.state(name) else {
        shown["error"] = json!(format!(
            "State '{name}' referenced in metadata not found in policy"
        ));
        return Ok(shown);
    };
    shown["current_state"] = json!(name);
    shown["next_state"] = Value::Null;
    if let Some(action) = state.actions.get(next_action(&managed)) {
        shown["current_action"] = json!(action.name());
        return Ok(shown);
    }
    shown["current_action"] = json!(TRANSITION);
    if meta.closed && state.transitions.iter().any(Transition::counts) {
        return Err(IndexError::closed(&meta.name, &meta.uuid));
    }
    let facts = Facts::of(engine, meta, &managed, state, now_ms)?;
    let found: Vec<_> = state
        .transitions
        .iter()
        .map(|transition| evaluated(&facts, transition))
        .collect();
    let next = found.iter().find(|found| found["condition_met"] == true);
    shown["next_state"] = next.map_or(Value::Null, |next| next["state_name"].clone());
    shown["transition_evaluation"] = json!(found);
    Ok(shown)
}

fn evaluated(facts: &Facts, transition: &Transition) -> Value {
    let mut shown = Map::new();
    let mut show = |key: &str, value: Value| shown.insert(key.to_owned(), value);
    show("state_name", json!(transition.state_name));
    let condition = transition.conditions.as_ref();
    let condition = condition.unwrap_or(&crate::ism::Condition::Always);
    if let Some(judged) = facts.judge(condition) {
        show("condition_met", json!(judged.met));
        show("condition_type", json!(judged.name));
        if !judged.required.is_empty() {
            show("current_value", json!(judged.current));
            show("required_value", json!(judged.required));
        }
    } else {
        let name = condition.since().map(|(name, _)| name);
        show("condition_met", json!(false));
        show("condition_type", json!(name));
        show("current_value", json!("known only when the policy runs"));
    }
    Value::Object(shown)
}

#[cfg(test)]
mod tests;
