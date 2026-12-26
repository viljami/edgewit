//! The Model Context Protocol (ADR 0352), over which programs outside Edgewit use its tools: what a message asks, and how
//! it is answered. Nothing is kept between two messages.
//! <https://modelcontextprotocol.io/specification/2025-11-25/>

use serde_json::{Map, Value, json};

use crate::catalog::Offer;

/// The versions of the protocol that the server speaks. A client that wants another one is offered the last of these.
const VERSIONS: [&str; 3] = ["2025-03-26", "2025-06-18", "2025-11-25"];

/// The codes of errors, as JSON-RPC has them.
const PARSE: i32 = -32700;
const NO_METHOD: i32 = -32601;
const PARAMS: i32 = -32602;
const INTERNAL: i32 = -32603;

/// What a message wants.
#[derive(Debug, Clone, PartialEq)]
pub enum Wish {
    /// Nothing: it only tells something.
    Nothing,
    /// This answer, which needs no tools.
    Answer(Value),
    /// To know the tools.
    List { id: Value },
    /// To have a tool used.
    Call {
        id: Value,
        name: String,
        arguments: Map<String, Value>,
    },
}

fn answer(id: &Value, result: Value) -> Value {
    let mut answer = json!({"jsonrpc": "2.0", "id": id});
    answer["result"] = result;
    answer
}

fn error(id: &Value, code: i32, message: impl Into<String>) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message.into()}})
}

fn unread(why: &str) -> Wish {
    let message = format!("Parse error: {why}");
    Wish::Answer(error(&Value::Null, PARSE, message))
}

/// The answer to `initialize`.
fn welcome(params: &Value, version: &str) -> Value {
    let wanted = params["protocolVersion"].as_str().unwrap_or_default();
    let known = VERSIONS.iter().find(|version| **version == wanted);
    json!({
        "protocolVersion": known.unwrap_or(&VERSIONS[VERSIONS.len() - 1]),
        "capabilities": {
            "prompts": {"listChanged": false},
            "resources": {"subscribe": false, "listChanged": false},
            "tools": {"listChanged": false},
        },
        "serverInfo": {"name": "Edgewit", "version": version},
        "instructions": "Edgewit is a search engine. Its tools look into its indices, with the rights of the user who is signed in.",
    })
}

/// What the message `body` wants from a server of this `version`.
#[must_use]
pub fn read(body: &[u8], version: &str) -> Wish {
    if body.is_empty() {
        return unread("empty body");
    }
    let Ok(Value::Object(message)) = serde_json::from_slice(body) else {
        return unread("Failed to read value");
    };
    let id = message.get("id").filter(|id| !id.is_null());
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        if message.contains_key("result") || message.contains_key("error") {
            let why = "Internal server error: Unknown message type";
            return Wish::Answer(error(&Value::Null, INTERNAL, why));
        }
        return unread("neither a request nor a notification");
    };
    let Some(id) = id.cloned() else {
        return Wish::Nothing;
    };
    let params = message.get("params").unwrap_or(&Value::Null);
    let result = match method {
        "initialize" if params.is_object() => welcome(params, version),
        "initialize" => {
            return Wish::Answer(error(&id, PARAMS, "[params] is missing"));
        }
        "ping" => json!({}),
        "prompts/list" => json!({"prompts": []}),
        "resources/list" => json!({"resources": []}),
        "resources/templates/list" => json!({"resourceTemplates": []}),
        "tools/list" => return Wish::List { id },
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or_default().to_owned();
            let arguments = params["arguments"].as_object().cloned();
            let arguments = arguments.unwrap_or_default();
            return Wish::Call {
                id,
                name,
                arguments,
            };
        }
        other => {
            let why = format!("Missing handler for request type: {other}");
            return Wish::Answer(error(&id, NO_METHOD, why));
        }
    };
    Wish::Answer(answer(&id, result))
}

/// The answer to `tools/list`.
#[must_use]
pub fn listed(id: &Value, offers: &[Offer]) -> Value {
    let tools = offers.iter().map(|offer| {
        let schema = offer.attributes.get("input_schema");
        let schema = schema.and_then(|text| serde_json::from_str::<Value>(text).ok());
        json!({
            "name": offer.name,
            "description": offer.description,
            "inputSchema": schema.unwrap_or_else(|| json!({"type": "object"})),
        })
    });
    answer(id, json!({"tools": tools.collect::<Value>()}))
}

/// The answer to `tools/call`: what the tool brought, or why it failed.
#[must_use]
pub fn called(id: &Value, brought: Result<String, String>) -> Value {
    match brought {
        Ok(text) => {
            let content = [json!({"type": "text", "text": text})];
            answer(id, json!({"content": content, "isError": false}))
        }
        Err(why) => error(id, INTERNAL, why),
    }
}

/// The answer to `tools/call` for a tool that is not served.
#[must_use]
pub fn unknown(id: &Value, name: &str) -> Value {
    let mut answer = error(id, PARAMS, format!("Unknown tool: {name}"));
    answer["error"]["data"] = format!("Tool not found: {name}").into();
    answer
}

#[cfg(test)]
mod tests;
