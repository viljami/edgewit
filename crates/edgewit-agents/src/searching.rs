//! Agents that write the query of a search (ADR 0506): what one is asked, and the query in its answer. The prompts are
//! OpenSearch's.
//! <https://docs.opensearch.org/3.10/vector-search/ai-search/agentic-search/index/>

use edgewit_ml::{
    Refusal,
    agent::{Agent, Kind},
};
use serde_json::{Map, Value};

use crate::Params;

/// The tool whose call has the name of the index.
const PLANNER: &str = "QueryPlanningTool";

const NO_QUERY: &str = "No valid 'dsl_query' found in conversational agent response. The agent must return a JSON object with 'dsl_query' field. Please check the agent configuration and prompts.";

/// The query that an agent wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Written {
    pub query: String,
    pub steps: Option<String>,
    pub memory: Option<String>,
    pub index: Option<String>,
}

/// Whether `agent` can be asked `asked`.
///
/// # Errors
///
/// It runs its tools one after another, and gets several indices or a conversation.
pub fn fits(agent: &Agent, asked: &Value) -> Result<(), Refusal> {
    if agent.kind()? != Kind::Flow {
        return Ok(());
    }
    if asked.get("memory_id").is_some() {
        return Err(Refusal::bad("Flow agent does not support memory_id"));
    }
    if indices(asked).len() > 1 {
        return Err(Refusal::bad("Flow agent does not support multiple indices"));
    }
    Ok(())
}

fn indices(asked: &Value) -> Vec<&str> {
    let indices = asked["indices"].as_array().into_iter().flatten();
    indices.filter_map(Value::as_str).collect()
}

/// What `agent` is asked for the search `asked`, which has a `question`, perhaps `indices`, and more parameters for the
/// agent.
///
/// # Errors
///
/// The agent is of a kind that writes no queries.
pub fn asked(agent: &Agent, asked: &Value) -> Result<Params, Refusal> {
    let is_flow = match agent.kind()? {
        Kind::Flow => true,
        Kind::Conversational => false,
        Kind::ConversationalFlow | Kind::Planning => {
            let why = format!("Unsupported agent type: {}", agent.kind);
            return Err(Refusal::bad(why));
        }
    };
    let mut params = Params::new();
    for (name, value) in asked.as_object().into_iter().flatten() {
        if let Some(text) = value.as_str() {
            params.insert(name.clone(), text.to_owned());
        }
    }
    let indices = indices(asked);
    if !indices.is_empty() {
        let names = indices.join(", ");
        let names = if is_flow { names } else { format!("[{names}]") };
        params.insert("index_name".to_owned(), names);
    }
    if !is_flow {
        let own = agent.llm.as_ref().and_then(|llm| llm.parameters.as_ref());
        let system = include_str!("searching/system.txt");
        let user = include_str!("searching/user.txt");
        for (name, prompt) in [("system_prompt", system), ("user_prompt", user)] {
            if own.is_none_or(|own| !own.contains_key(name)) {
                params.insert(name.to_owned(), prompt.to_owned());
            }
        }
    }
    params.insert("verbose".to_owned(), "true".to_owned());
    Ok(params)
}

/// The query in the `parts` of the answer of `agent`.
///
/// # Errors
///
/// There is none.
pub fn written(agent: &Agent, parts: &[Value]) -> Result<Written, Refusal> {
    let texts = parts.iter().filter_map(|part| {
        let text = part["result"].as_str()?;
        (!text.trim().is_empty()).then(|| (part["name"].as_str().unwrap_or_default(), text))
    });
    if agent.kind()? == Kind::Flow {
        let mut texts = texts;
        let query = texts.next().map(|(_, text)| text.to_owned());
        let query = query.ok_or_else(|| {
            Refusal::bad("Flow agent did not return valid DSL query. Please check the agent configuration and ensure it returns a query.")
        })?;
        return Ok(Written {
            query,
            ..Written::default()
        });
    }
    let mut found = Written::default();
    let mut query = None;
    let (mut said, mut summary) = (Vec::new(), None);
    for (name, text) in texts {
        match name {
            "memory_id" => found.memory = Some(text.to_owned()),
            "response" => {
                let Some(answer) = object(text) else {
                    continue;
                };
                if let Some(dsl) = answer.get("dsl_query").filter(|dsl| !dsl.is_null()) {
                    query = Some(dsl.to_string());
                }
                let turn = Turn::of(&answer);
                found.index = turn.index.or(found.index);
                said.extend(turn.said);
                let text = answer.get("agent_steps_summary").and_then(Value::as_str);
                let text = text.filter(|text| !text.trim().is_empty());
                summary = text.map(str::to_owned).or(summary);
            }
            _ => {}
        }
    }
    found.query = query.ok_or_else(|| Refusal::bad(NO_QUERY))?;
    found.steps = if said.is_empty() {
        summary
    } else {
        Some(said.join("\n"))
    };
    Ok(found)
}

/// The object in JSON that begins with the first `{` of `text`.
#[must_use]
pub fn object(text: &str) -> Option<Map<String, Value>> {
    let text = &text[text.find('{')?..];
    let mut read = serde_json::Deserializer::from_str(text).into_iter();
    read.next()?.ok()
}

/// What a model said when it called a tool.
#[derive(Debug, Default)]
struct Turn {
    said: Option<String>,
    index: Option<String>,
}

impl Turn {
    /// Reads the answer of a model behind `OpenAI`'s interface, or behind the one of Claude on Bedrock.
    fn of(answer: &Map<String, Value>) -> Self {
        let answer = |path: &str| {
            let (first, rest) = path.split_once('/').unwrap_or((path, ""));
            answer.get(first)?.pointer(&format!("/{rest}"))
        };
        let filled = |value: &Value| {
            let text = value.as_str().filter(|text| !text.trim().is_empty());
            text.map(str::to_owned)
        };
        if let Some(Value::Array(content)) = answer("output/message/content") {
            let calls: Vec<&Value> = { content.iter() }
                .filter_map(|part| part.get("toolUse"))
                .collect();
            if calls.is_empty() {
                return Self::default();
            }
            let said: Vec<String> = { content.iter() }
                .filter_map(|part| filled(&part["text"]))
                .collect();
            let calls = calls.iter().filter(|call| call["name"] == PLANNER);
            let mut index = calls.filter_map(|call| filled(&call["input"]["index_name"]));
            return Self {
                said: (!said.is_empty()).then(|| said.join("\n")),
                index: index.next_back(),
            };
        }
        let Some(message) = answer("choices/0/message") else {
            return Self::default();
        };
        let Some(calls) = message["tool_calls"].as_array() else {
            return Self::default();
        };
        let calls = { calls.iter() }.map(|call| &call["function"]);
        let mut calls = calls.filter(|call| call["name"] == PLANNER);
        let index = calls.find_map(|call| {
            let given = object(call["arguments"].as_str()?)?;
            filled(given.get("index_name")?)
        });
        Self {
            said: filled(&message["content"]),
            index,
        }
    }
}

#[cfg(test)]
mod tests;
