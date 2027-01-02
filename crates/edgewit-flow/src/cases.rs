//! The templates that Edgewit brings (`use_case`), made of the steps in `cases/cases.json`.
//!
//! `${{name}}` in a step stands for a parameter. One that stands for nothing stays, since it can be what another step brings.
//! A field with `${{?name}}` is left out when it stands for nothing.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{
    Refusal,
    template::{PROVISION, Template},
    workflow::Texts,
};

/// The version of all these templates.
const VERSION: &str = "1.0.0";
/// The versions of OpenSearch that they are for, unless one says something else.
const FOR: [&str; 2] = ["2.12.0", "3.0.0"];

/// Read once for each template that is asked for, which is seldom.
const CASES: &str = include_str!("cases/cases.json");

#[derive(Deserialize)]
struct Brought {
    steps: BTreeMap<String, Value>,
    /// What the parameters are that nobody gives.
    defaults: BTreeMap<String, Texts>,
    cases: BTreeMap<String, UseCase>,
}

#[derive(Deserialize)]
struct UseCase {
    name: String,
    description: String,
    /// What the template says as its `use_case`.
    says: String,
    /// The names of its steps and of its defaults. Of two that give the same parameter, the later one counts.
    steps: Vec<String>,
    defaults: Vec<String>,
    /// Parameters that nobody can change, which others fill in.
    fixed: Texts,
    /// Parameters that have no default.
    required: Vec<String>,
    compatibility: Option<[String; 2]>,
}

/// `text` with what its `${{ }}` stand for, or `None` when one of `${{?name}}` stands for nothing.
fn filled(text: &str, params: &Texts) -> Option<String> {
    let mut filled = String::new();
    let mut rest = text;
    while let Some((start, after)) = rest.split_once("${{") {
        let (name, end) = after.split_once("}}")?;
        filled += start;
        match (params.get(name.trim_start_matches('?')), name) {
            (Some(value), _) => filled += value,
            (None, name) if name.starts_with('?') => return None,
            (None, name) => filled.extend(["${{", name, "}}"]),
        }
        rest = end;
    }
    Some(filled + rest)
}

fn fill(value: &Value, params: &Texts) -> Option<Value> {
    Some(match value {
        Value::String(text) => {
            let filled = filled(text, params)?;
            let list = filled
                .starts_with('[')
                .then(|| serde_json::from_str::<Vec<Value>>(&filled).ok());
            list.flatten().map_or_else(|| filled.into(), Value::from)
        }
        Value::Array(list) => list
            .iter()
            .filter_map(|value| fill(value, params))
            .collect(),
        Value::Object(fields) => {
            let fields = fields
                .iter()
                .filter_map(|(name, value)| Some((filled(name, params)?, fill(value, params)?)));
            Value::Object(fields.collect::<Map<_, _>>())
        }
        other => other.clone(),
    })
}

/// The parameters in the body of a request.
fn given(body: &Value) -> Result<Texts, Refusal> {
    let reason = "failure parsing request body when a use case is given, make sure to provide a map with values that are \
                  either Strings, Arrays, or Map of Strings to Strings";
    let fields = body.as_object().ok_or_else(|| Refusal::bad(reason))?;
    let texts = fields.iter().map(|(name, value)| {
        let text = value.as_str().map(str::to_owned);
        (name.clone(), text.unwrap_or_else(|| value.to_string()))
    });
    Ok(texts.collect())
}

/// The template of the use case `name`, with what the `body` has in place of its defaults.
///
/// # Errors
///
/// There is no such use case, or something is missing that has no default.
pub fn template(name: &str, body: Option<&Value>) -> Result<Template, Refusal> {
    let brought: Brought = serde_json::from_str(CASES).map_err(|_| Refusal::content())?;
    let case = brought.cases.get(name).ok_or_else(|| {
        Refusal::bad(format!(
            "Unable to find substitution ready file for use case: {name}"
        ))
    })?;
    let given = body.map(given).transpose()?.unwrap_or_default();
    let required = case.required.iter().map(String::as_str);
    let missing: Vec<&str> = required.filter(|name| !given.contains_key(*name)).collect();
    if !missing.is_empty() {
        return Err(Refusal::bad(format!(
            "Missing the following required parameters for use case [{name}] : [{}]",
            missing.join(", ")
        )));
    }
    let defaults = case
        .defaults
        .iter()
        .filter_map(|name| brought.defaults.get(name));
    let mut params: Texts = defaults
        .flatten()
        .map(|(a, b)| (a.clone(), b.clone()))
        .collect();
    for (name, value) in given {
        if params.contains_key(&name) || case.required.contains(&name) {
            params.insert(name, value);
        }
    }
    let fixed = case
        .fixed
        .iter()
        .filter_map(|(name, text)| Some((name.clone(), filled(text, &params)?)));
    let fixed: Texts = fixed.collect();
    params.extend(fixed);
    let nodes = case.steps.iter().filter_map(|name| brought.steps.get(name));
    let mut nodes: Vec<Value> = nodes.filter_map(|node| fill(node, &params)).collect();
    let ids: Vec<String> = nodes
        .iter()
        .filter_map(|node| node["id"].as_str().map(str::to_owned))
        .collect();
    // A step can follow one of several that the use case may have.
    for node in &mut nodes {
        if let Some(before) = node
            .get_mut("previous_node_inputs")
            .and_then(Value::as_object_mut)
        {
            before.retain(|id, _| ids.contains(id));
        }
    }
    let versions = case.compatibility.clone();
    let versions = versions.unwrap_or_else(|| FOR.map(str::to_owned));
    Template::parse(&json!({
        "name": case.name,
        "description": case.description,
        "use_case": case.says,
        "version": {"template": VERSION, "compatibility": versions},
        "workflows": {PROVISION: {"nodes": nodes}},
    }))
}

#[cfg(test)]
mod tests;
