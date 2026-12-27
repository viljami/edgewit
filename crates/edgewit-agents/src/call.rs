//! What the tools of an agent are called with.

use edgewit_ml::{Refusal, agent::Tool, template::fill};
use serde_json::Value;

use crate::{Params, prompt::QUESTION};

/// The parameter with the names of the tools that a request wants to have used.
const SELECTED: &str = "selected_tools";

/// The names of what a tool must have, when it is to get nothing else.
const REQUIRED: &str = "required_parameters";

/// What a model wrote to call a tool.
const GENERATED: &str = "llm_generated_input";

const INPUT: &str = "input";

/// The texts of a list in JSON; `None` when `text` is no list.
#[must_use]
pub fn listed(text: &str) -> Option<Vec<String>> {
    let values: Vec<Value> = serde_json::from_str(text).ok()?;
    Some(values.iter().map(written).collect())
}

fn written(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

/// The names and texts of an object in JSON; none when `text` is something else.
fn object(text: &str) -> Params {
    match serde_json::from_str(text) {
        Ok(Value::Object(fields)) => {
            let fields = fields.iter().filter(|(_, value)| !value.is_null());
            fields
                .map(|(name, value)| (name.clone(), written(value)))
                .collect()
        }
        _ => Params::new(),
    }
}

/// Those of `tools` that a request with `params` wants, in the order in which it wants them.
#[must_use]
pub fn selected<'a>(tools: &'a [Tool], params: &Params) -> Vec<&'a Tool> {
    let Some(names) = params.get(SELECTED).filter(|names| !names.is_empty()) else {
        return tools.iter().collect();
    };
    let names = listed(names).unwrap_or_default();
    let found = |name: &String| tools.iter().find(|tool| tool.name() == name);
    names.iter().filter_map(found).collect()
}

/// What `tool` is called with in a request with `params`: its own parameters, then those, of which `tool.name` counts as
/// `name`, then what it has fixed.
#[must_use]
pub fn of_request(tool: &Tool, params: &Params) -> Params {
    let mut own = tool.parameters.clone().unwrap_or_default();
    own.extend(params.clone());
    let (name, kind) = (format!("{}.", tool.name()), format!("{}.", tool.kind));
    for (key, value) in params {
        if let Some(short) = key
            .strip_prefix(&name)
            .filter(|name| *name != "description")
        {
            own.remove(key);
            own.insert(short.to_owned(), value.clone());
        } else if key.starts_with(&kind) {
            own.remove(key);
        }
    }
    own.extend(tool.config.clone().unwrap_or_default());
    own
}

/// What `tool` is called with when a model wrote `input`, in a chat with `params`.
///
/// # Errors
///
/// A text leads back to itself.
pub fn of_model(tool: &Tool, params: &Params, input: &str) -> Result<Params, Refusal> {
    let mut own = tool.parameters.clone().unwrap_or_default();
    let name = format!("{}.", tool.name());
    let short: Params = own
        .iter()
        .filter_map(|(key, value)| Some((key.strip_prefix(&name)?.to_owned(), value.clone())))
        .collect();
    own.extend(short);
    let fixed = tool.config.clone().unwrap_or_default();
    own.extend(fixed.clone());
    own.insert(GENERATED.to_owned(), input.to_owned());
    own.extend(object(input));
    // What is fixed is so for a model too.
    own.extend(fixed.clone());
    match own.get(INPUT) {
        Some(text) => {
            let text = fill(text, "parameters", &own)?;
            if fixed.contains_key(INPUT) {
                own.extend(object(&text));
            }
            own.insert(INPUT.to_owned(), text);
        }
        None => {
            own.insert(INPUT.to_owned(), input.to_owned());
        }
    }
    let mut all = params.clone();
    all.extend(own);
    Ok(all)
}

/// What the model of `tool` is called with when another model wrote `input`, in a chat with `params`.
#[must_use]
pub fn of_question(tool: &Tool, params: &Params, input: &str) -> Params {
    let mut all = params.clone();
    all.extend(tool.parameters.clone().unwrap_or_default());
    all.insert(QUESTION.to_owned(), input.to_owned());
    all
}

/// What a tool reads of `params`: also what `input` has, when that is an object.
#[must_use]
pub fn read(tool: &Tool, params: &Params) -> Params {
    let mut own = params.clone();
    let required = tool.attributes.as_ref().and_then(|all| all.get(REQUIRED));
    if let Some(required) = required.and_then(|names| listed(names)) {
        own.retain(|name, _| required.contains(name));
    }
    if let Some(input) = own.get(INPUT)
        && let Ok(input) = fill(input, "parameters", params)
    {
        let inside = object(&input);
        own.insert(INPUT.to_owned(), input);
        own.extend(inside);
    }
    own
}

#[cfg(test)]
mod tests;
