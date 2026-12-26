//! How models are told about tools, and where their answers have the calls of tools. An interface sets parameters that a
//! user could also set, one by one, for a model that takes something else.

use edgewit_ml::{
    Refusal,
    agent::{INTERFACE, INTERFACES},
    template::{fill_from, quoted},
};
use serde_json::{Value, json};

use crate::{Params, catalog::Offer};

/// Values that are JSON already.
const RAW: &str = "no_escape_params";

/// The template of a tool, and what it is filled into.
pub const TOOL_TEMPLATE: &str = "tool_template";
pub const TOOLS: &str = "_tools";
pub const TOOL_CONFIGS: &str = "tool_configs";

/// Where the answer has its text.
pub const TEXT: &str = "llm_response_filter";
/// Where the text has the answer in it.
pub const LAST_TEXT: &str = "llm_final_response_post_filter";
/// Where the answer has its calls, and what they are made of.
pub const CALLS: &str = "tool_calls_path";
pub const CALL_NAME: &str = "tool_calls.tool_name";
pub const CALL_INPUT: &str = "tool_calls.tool_input";
pub const CALL_ID: &str = "tool_calls.id_path";
/// Where the answer says why it ends, and what it says there when it calls a tool.
pub const END: &str = "llm_finish_reason_path";
pub const END_CALL: &str = "llm_finish_reason_tool_use";
/// Where the answer has the message with the calls, which goes back to the model, or how that is written.
pub const CALL_MESSAGE: &str = "interaction_template.assistant_tool_calls_path";
pub const CALL_TEMPLATE: &str = "interaction_template.assistant_tool_calls";
/// How the outcome of a call is written.
pub const OUTCOME: &str = "interaction_template.tool_response";
/// How what was said before is written.
pub const SAID_QUESTION: &str = "chat_history_template.user_question";
pub const SAID_ANSWER: &str = "chat_history_template.ai_response";

/// Set when the model does not take every JSON Schema.
const PLAIN_SCHEMA: &str = "gemini.schema.cleaner";

const JSON_PARAMS: &str = "_chat_history,_tools,_interactions,tool_configs";

const OPENAI: [(&str, &str); 15] = [
    (TEXT, "$.choices[0].message.content"),
    (
        TOOL_TEMPLATE,
        r#"{"type": "function", "function": { "name": "${tool.name}", "description": "${tool.description}", "parameters": ${tool.attributes.input_schema}, "strict": ${tool.attributes.strict:-false} } }"#,
    ),
    (CALLS, "$.choices[0].message.tool_calls"),
    (CALL_NAME, "function.name"),
    (CALL_INPUT, "function.arguments"),
    (CALL_ID, "id"),
    (
        TOOL_CONFIGS,
        r#", "tools": [${parameters._tools:-}], "parallel_tool_calls": false"#,
    ),
    ("tool_choice", "auto"),
    ("parallel_tool_calls", "false"),
    (CALL_MESSAGE, "$.choices[0].message"),
    (
        OUTCOME,
        r#"{"role":"tool","tool_call_id":"${_interactions.tool_call_id}","content":"${_interactions.tool_response}"}"#,
    ),
    (
        SAID_QUESTION,
        r#"{"role":"user","content":"${_chat_history.message.question}"}"#,
    ),
    (
        SAID_ANSWER,
        r#"{"role":"assistant","content":"${_chat_history.message.response}"}"#,
    ),
    (END, "$.choices[0].finish_reason"),
    (END_CALL, "tool_calls"),
];

/// What both interfaces of Bedrock have.
const BEDROCK: [(&str, &str); 5] = [
    (TEXT, "$.output.message.content[0].text"),
    (
        TOOL_TEMPLATE,
        r#"{"toolSpec":{"name":"${tool.name}","description":"${tool.description}","inputSchema": {"json": ${tool.attributes.input_schema} } }}"#,
    ),
    (CALL_MESSAGE, "$.output.message"),
    (
        SAID_QUESTION,
        r#"{"role":"user","content":[{"text":"${_chat_history.message.question}"}]}"#,
    ),
    (
        SAID_ANSWER,
        r#"{"role":"assistant","content":[{"text":"${_chat_history.message.response}"}]}"#,
    ),
];

const CLAUDE: [(&str, &str); 8] = [
    (CALLS, "$.output.message.content[*].toolUse"),
    (CALL_NAME, "name"),
    (CALL_INPUT, "input"),
    (CALL_ID, "toolUseId"),
    (
        TOOL_CONFIGS,
        r#", "toolConfig": {"tools": [${parameters._tools:-}]}"#,
    ),
    (
        OUTCOME,
        r#"{"role":"user","content":[{"toolResult":{"toolUseId":"${_interactions.tool_call_id}","content":[{"text":"${_interactions.tool_response}"}]}}]}"#,
    ),
    (END, "$.stopReason"),
    (END_CALL, "tool_use"),
];

/// This model writes its calls into its text.
const DEEPSEEK: [(&str, &str); 7] = [
    (LAST_TEXT, "$.message.content[0].text"),
    (CALLS, "_llm_response.tool_calls"),
    (CALL_NAME, "tool_name"),
    (CALL_INPUT, "input"),
    (CALL_ID, "id"),
    (END, "_llm_response.stop_reason"),
    (END_CALL, "tool_use"),
];

const GEMINI: [(&str, &str); 14] = [
    (TEXT, "$.candidates[0].content.parts[0].text"),
    (
        TOOL_TEMPLATE,
        r#"{"name":"${tool.name}","description":"${tool.description}","parameters":${tool.attributes.input_schema}}"#,
    ),
    (PLAIN_SCHEMA, "true"),
    (CALLS, "$.candidates[0].content.parts[*].functionCall"),
    (CALL_NAME, "name"),
    (CALL_INPUT, "args"),
    (CALL_ID, "name"),
    (
        TOOL_CONFIGS,
        r#", "tools": [{"functionDeclarations": [${parameters._tools:-}]}], "toolConfig": {"functionCallingConfig": {"mode": "AUTO"}}"#,
    ),
    (CALL_MESSAGE, "$.candidates[0].content"),
    (
        OUTCOME,
        r#"{"role":"user","parts":[{"functionResponse":{"name":"${_interactions.tool_call_id}","response":{"text":"${_interactions.tool_response}"}}}]}"#,
    ),
    (
        SAID_QUESTION,
        r#"{"role":"user","parts":[{"text":"${_chat_history.message.question}"}]}"#,
    ),
    (
        SAID_ANSWER,
        r#"{"role":"model","parts":[{"text":"${_chat_history.message.response}"}]}"#,
    ),
    (END, "$.candidates[0].finishReason"),
    // It ends a call as it ends an answer.
    (END_CALL, "N/A"),
];

/// Which interface the model has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interface {
    OpenAi,
    Claude,
    DeepSeek,
    Gemini,
}

impl Interface {
    /// The one that `params` name, if any.
    ///
    /// # Errors
    ///
    /// There is none with this name.
    pub fn of(params: &Params) -> Result<Option<Self>, Refusal> {
        let Some(name) = params.get(INTERFACE).map(|name| name.trim()) else {
            return Ok(None);
        };
        if name.is_empty() {
            return Ok(None);
        }
        let known =
            INTERFACES
                .iter()
                .zip([Self::OpenAi, Self::Claude, Self::DeepSeek, Self::Gemini]);
        let mut known = known.filter(|(known, _)| known.eq_ignore_ascii_case(name));
        let found = known.next().map(|(_, interface)| interface);
        found
            .map(Some)
            .ok_or_else(|| Refusal::bad("Invalid _llm_interface"))
    }

    /// Sets the parameters that the interface stands for.
    pub fn configure(self, params: &mut Params) {
        let raw = match self {
            Self::DeepSeek => "_chat_history,_interactions",
            _ => JSON_PARAMS,
        };
        let parts: [&[(&str, &str)]; 2] = match self {
            Self::OpenAi => [&OPENAI, &[]],
            Self::Claude => [&BEDROCK, &CLAUDE],
            Self::DeepSeek => [&BEDROCK, &DEEPSEEK],
            Self::Gemini => [&GEMINI, &[]],
        };
        params
            .entry(RAW.to_owned())
            .or_insert_with(|| raw.to_owned());
        for (name, value) in parts.into_iter().flatten() {
            params.insert((*name).to_owned(), (*value).to_owned());
        }
    }

    /// The message with what the call `id` of a tool brought.
    fn outcome(self, id: &str, text: &str) -> Option<String> {
        let inside = json!({"tool_call_id": id, "tool_result": {"text": text}}).to_string();
        let message = json!({"role": "user", "content": [{"text": inside}]});
        (self == Self::DeepSeek).then(|| message.to_string())
    }
}

/// The message with what the call `id` of a tool brought, as `params` say that it is written.
///
/// # Errors
///
/// The template leads back to itself.
pub fn outcome(params: &Params, id: &str, text: &str) -> Result<Option<String>, Refusal> {
    let own = Interface::of(params)?.and_then(|interface| interface.outcome(id, text));
    if own.is_some() {
        return Ok(own);
    }
    let Some(template) = params.get(OUTCOME) else {
        return Ok(None);
    };
    let values = [
        ("tool_call_id".to_owned(), quoted(id)),
        ("tool_response".to_owned(), quoted(text)),
    ];
    // What a tool brings is no template.
    Ok(Some(replaced(template, "${_interactions.", &values)))
}

/// `template` with each placeholder of `values`, which begins with `start`, in one pass: what goes in is not looked at.
#[must_use]
pub fn replaced(template: &str, start: &str, values: &[(String, String)]) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(at) = rest.find(start) {
        out.push_str(&rest[..at]);
        let inside = &rest[at + start.len()..];
        let Some((name, after)) = inside.split_once('}') else {
            rest = &rest[at..];
            break;
        };
        let whole = &rest[at..rest.len() - after.len()];
        let value = values.iter().find(|(known, _)| known == name);
        out.push_str(value.map_or(whole, |(_, value)| value));
        rest = after;
    }
    out + rest
}

/// `schema` without `additionalProperties`, which some models refuse.
fn plain(schema: &str) -> String {
    fn clean(schema: &mut Value) {
        let Value::Object(fields) = schema else {
            return;
        };
        fields.remove("additionalProperties");
        if let Some(Value::Object(properties)) = fields.get_mut("properties") {
            properties.values_mut().for_each(clean);
        }
        if let Some(items) = fields.get_mut("items") {
            clean(items);
        }
    }
    serde_json::from_str(schema).map_or_else(
        |_| schema.to_owned(),
        |mut value: Value| {
            clean(&mut value);
            value.to_string()
        },
    )
}

/// Puts `offers` into `params`, each as the template there writes it.
///
/// # Errors
///
/// The template leads back to itself.
pub fn offer(params: &mut Params, offers: &[Offer]) -> Result<(), Refusal> {
    let Some(template) = params.get(TOOL_TEMPLATE) else {
        return Ok(());
    };
    let written = offers.iter().map(|offer| {
        let mut values: Params = offer
            .attributes
            .iter()
            .map(|(name, value)| (format!("attributes.{name}"), value.clone()))
            .collect();
        if params.contains_key(PLAIN_SCHEMA)
            && let Some(schema) = values.get_mut("attributes.input_schema")
        {
            *schema = plain(schema);
        }
        values.insert("name".to_owned(), quoted(&offer.name));
        values.insert("description".to_owned(), quoted(&offer.description));
        fill_from(template, "${tool.", &values)
    });
    let written = written.collect::<Result<Vec<_>, _>>()?;
    params.insert(TOOLS.to_owned(), written.join(", "));
    if offers.is_empty() {
        // Models refuse a list of tools without any.
        params.insert(TOOL_CONFIGS.to_owned(), String::new());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
