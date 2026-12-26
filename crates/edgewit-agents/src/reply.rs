//! What the answer of a model means: it calls a tool, or it is the answer of the agent.

use edgewit_ml::{Refusal, jsonpath::Path};
use serde_json::{Map, Value};

use crate::{
    Params,
    interface::{
        CALL_ID, CALL_INPUT, CALL_MESSAGE, CALL_NAME, CALL_TEMPLATE, CALLS, END, END_CALL,
        LAST_TEXT, TEXT, replaced,
    },
};

/// How a path into the text of an answer begins, instead of one into the answer.
const IN_TEXT: &str = "_llm_response.";

/// What a model wants.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reply {
    /// All that it said.
    pub said: String,
    pub thought: String,
    /// The answer to the question.
    pub answer: Option<String>,
    pub call: Option<Call>,
}

/// A call of a tool.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Call {
    pub tool: String,
    pub input: String,
    pub id: String,
    /// The message with the call, which the model is shown again.
    pub message: Option<String>,
}

fn text_of(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

pub(crate) fn unreadable(path: &str) -> Refusal {
    Refusal {
        kind: "path_not_found_exception",
        ..Refusal::status(500, format!("No results for path: {path}"))
    }
}

/// What `path` leads to in `value`.
fn at(value: &Value, path: &str) -> Result<Option<Value>, Refusal> {
    let path = if path.starts_with('$') {
        path.to_owned()
    } else {
        format!("$.{path}")
    };
    Ok(Path::parse(&path)?.read(value))
}

/// What the path in the parameter `name` leads to in `answer`, or in `text`.
pub(crate) fn found(
    params: &Params,
    name: &str,
    answer: &Value,
    text: Option<&Value>,
) -> Result<Option<Value>, Refusal> {
    let Some(path) = params.get(name) else {
        return Ok(None);
    };
    let Some(path) = path.strip_prefix(IN_TEXT) else {
        return at(answer, path);
    };
    let inside = text.and_then(Value::as_str);
    let inside: Option<Value> = inside.and_then(|text| serde_json::from_str(text).ok());
    inside.map_or(Ok(None), |inside| at(&inside, path))
}

/// `message` with only its first call: the others would never get an outcome, which models refuse.
fn with_one_call(mut message: Value) -> Value {
    if let Some(Value::Array(calls)) = message.get_mut("tool_calls") {
        calls.truncate(1);
    }
    for part in ["content", "parts"] {
        let Some(Value::Array(parts)) = message.get_mut(part) else {
            continue;
        };
        let mut calls = 0;
        parts.retain(|part| {
            let is_call = part.get("toolUse").is_some() || part.get("functionCall").is_some();
            calls += usize::from(is_call);
            part.get("reasoningContent").is_none() && (!is_call || calls == 1)
        });
    }
    message
}

/// Reads an answer of a model with an interface for tools.
fn structured(params: &Params, answer: &Value) -> Result<Reply, Refusal> {
    let said = answer.to_string();
    let text = found(params, TEXT, answer, None)?;
    let calls = found(params, CALLS, answer, text.as_ref())?;
    let calls = match calls {
        Some(Value::Array(calls)) => calls,
        _ => Vec::new(),
    };
    if text.is_none() && calls.is_empty() {
        let path = params.get(TEXT).map(String::as_str).unwrap_or_default();
        return Err(unreadable(path));
    }
    let end = found(params, END, answer, text.as_ref())?;
    let end = end.as_ref().and_then(Value::as_str).unwrap_or_default();
    let wanted = params.get(END_CALL).map(String::as_str).unwrap_or_default();
    let is_call = text.is_none() || (!end.is_empty() && end.eq_ignore_ascii_case(wanted));
    if let Some(first) = calls.first().filter(|_| is_call) {
        let part = |name: &str| -> Result<String, Refusal> {
            let found = found(params, name, first, None)?;
            Ok(found.as_ref().map(text_of).unwrap_or_default())
        };
        let message = match (params.get(CALL_MESSAGE), params.get(CALL_TEMPLATE)) {
            (Some(path), _) => at(answer, path)?.map(|found| with_one_call(found).to_string()),
            (None, Some(template)) => {
                let calls = Value::from(vec![first.clone()]).to_string();
                let values = [("tool_calls".to_owned(), calls)];
                Some(replaced(template, "${_interactions.", &values))
            }
            (None, None) => None,
        };
        return Ok(Reply {
            said,
            call: Some(Call {
                tool: part(CALL_NAME)?,
                input: part(CALL_INPUT)?,
                id: part(CALL_ID)?,
                message,
            }),
            ..Reply::default()
        });
    }
    let text = text.as_ref().map(text_of).unwrap_or_default();
    let inside = params.get(LAST_TEXT).and_then(|path| {
        let whole = serde_json::from_str(&text).ok()?;
        at(&whole, path).ok()?
    });
    Ok(Reply {
        said,
        answer: Some(inside.as_ref().map_or(text, text_of)),
        ..Reply::default()
    })
}

/// The first object in JSON in `text` that is a reply, or an object that is all of it, and how it is written.
fn object_in(text: &str) -> Option<(Map<String, Value>, String)> {
    let inside = text.split_once("```json").map_or(text, |(_, rest)| {
        rest.rsplit_once("```").map_or(rest, |(inside, _)| inside)
    });
    let inside = inside.trim();
    if let Ok(Value::Object(fields)) = serde_json::from_str(inside) {
        return Some((fields, inside.to_owned()));
    }
    let known = ["thought", "action", "action_input", "final_answer"];
    let starts = inside.match_indices('{').map(|(from, _)| &inside[from..]);
    starts.into_iter().find_map(|rest| {
        let mut values = serde_json::Deserializer::from_str(rest).into_iter::<Value>();
        let Some(Ok(Value::Object(fields))) = values.next() else {
            return None;
        };
        let is_reply = known.iter().any(|name| fields.contains_key(*name));
        is_reply.then(|| (fields, rest[..values.byte_offset()].to_owned()))
    })
}

/// Reads what a model writes that was asked for `action` and `final_answer` in JSON.
fn written(fields: &Map<String, Value>, said: String) -> Reply {
    let part = |name: &str| {
        fields
            .get(name)
            .filter(|value| !value.is_null())
            .map(text_of)
    };
    Reply {
        said,
        thought: part("thought").unwrap_or_default(),
        answer: part("final_answer"),
        call: part("action").map(|tool| Call {
            tool,
            input: part("action_input").unwrap_or_default(),
            ..Call::default()
        }),
    }
}

/// What `answer`, the answer of a model that was asked with `params`, means.
///
/// # Errors
///
/// It has nothing where the interface of the model says that the answer is.
pub fn read(params: &Params, answer: &Map<String, Value>) -> Result<Reply, Refusal> {
    let whole = Value::from(answer.clone());
    let mut reply = match answer.get("response") {
        Some(text) if answer.len() == 1 => {
            let text = text_of(text);
            match object_in(&text) {
                Some((fields, said)) => written(&fields, said),
                None => Reply {
                    said: text,
                    ..Reply::default()
                },
            }
        }
        _ if params.contains_key(CALLS) => structured(params, &whole)?,
        _ => written(answer, whole.to_string()),
    };
    if reply.answer.is_none() && reply.call.is_none() {
        reply.answer = Some(reply.said.clone());
    }
    Ok(reply)
}

#[cfg(test)]
mod tests;
