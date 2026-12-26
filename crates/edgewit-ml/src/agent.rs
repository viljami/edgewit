//! Agents: models that use tools, or tools that run one after another (ADR 0351).

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Refusal,
    fields::{Fields, flag, list, object, text, texts, unsupported},
};

type Texts = BTreeMap<String, String>;

/// The most characters that a name may have.
const MAX_NAME: usize = 128;

/// The parameter that says how the model of an agent is told about tools.
pub const INTERFACE: &str = "_llm_interface";

/// The parameter that names the agent that does the steps of one that plans.
pub const EXECUTOR: &str = "executor_agent_id";

/// The interfaces that there are.
pub const INTERFACES: [&str; 4] = [
    "openai/v1/chat/completions",
    "bedrock/converse/claude",
    "bedrock/converse/deepseek_r1",
    "gemini/v1beta/generatecontent",
];

/// The kinds of agents that OpenSearch has and Edgewit does not.
const MISSING: [&str; 2] = ["AG_UI", "CONVERSATIONAL_V2"];

/// What an agent does with its tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// It runs them one after another.
    Flow,
    /// The same, in a conversation.
    ConversationalFlow,
    /// A model chooses among them until it can answer.
    Conversational,
    /// A model plans steps, which another agent does.
    Planning,
}

impl Kind {
    fn read(name: &str) -> Result<Self, Refusal> {
        let name = name.to_uppercase();
        match name.as_str() {
            "FLOW" => Ok(Self::Flow),
            "CONVERSATIONAL_FLOW" => Ok(Self::ConversationalFlow),
            "CONVERSATIONAL" => Ok(Self::Conversational),
            "PLAN_EXECUTE_AND_REFLECT" => Ok(Self::Planning),
            other if MISSING.contains(&other) => Err(Refusal::bad(format!(
                "agents of type [{}] are not supported by Edgewit",
                other.to_lowercase()
            ))),
            _ => Err(Refusal::bad("Invalid Agent Type")),
        }
    }
}

/// The model that an agent asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Llm {
    pub model_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Texts>,
}

/// What an agent can do.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tool {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// What it is called with, unless a request says otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Texts>,
    /// What a model is told about it, besides its description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attributes: Option<Texts>,
    #[serde(default)]
    pub include_output_in_agent_response: bool,
    /// What it is called with, whatever a request says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<Texts>,
}

impl Tool {
    pub(crate) fn read(value: &Value) -> Result<Self, Refusal> {
        let fields = object(value, "tool")?;
        let tool = Self {
            kind: text(fields, "type")?.ok_or_else(|| Refusal::bad("tool type is null"))?,
            name: text(fields, "name")?,
            description: text(fields, "description")?,
            parameters: texts(fields, "parameters")?,
            attributes: texts(fields, "attributes")?,
            include_output_in_agent_response: flag(fields, "include_output_in_agent_response")?
                .unwrap_or_default(),
            config: texts(fields, "config")?,
        };
        let mut parts = tool.parameters.iter().chain(&tool.config);
        if parts.any(|part| part.contains_key("output_processors")) {
            return Err(Refusal::bad(
                "[output_processors] is not supported by Edgewit",
            ));
        }
        Ok(tool)
    }

    /// What the agent calls it.
    #[must_use]
    pub fn name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.kind)
    }
}

/// Where an agent keeps what was said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Memory {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_size: Option<i64>,
}

impl Memory {
    fn read(value: &Value) -> Result<Self, Refusal> {
        let fields = object(value, "memory")?;
        unsupported(fields, &["memory_container_id"])?;
        Ok(Self {
            kind: text(fields, "type")?.ok_or_else(|| Refusal::bad("agent name is null"))?,
            window_size: fields.get("window_size").and_then(Value::as_i64),
        })
    }
}

/// An agent as it is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agent {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm: Option<Llm>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<Tool>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Texts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<Memory>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_type: Option<String>,
    pub created_time: i64,
    pub last_updated_time: i64,
}

/// The fields of an agent that Edgewit does not follow.
const UNSUPPORTED: [&str; 3] = ["model", "context_management", "context_management_name"];

fn llm(fields: &Fields) -> Result<Option<Llm>, Refusal> {
    let Some(value) = fields.get("llm").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let fields = object(value, "llm")?;
    let model_id = text(fields, "model_id")?.ok_or_else(|| Refusal::bad("model id is null"))?;
    Ok(Some(Llm {
        model_id,
        parameters: texts(fields, "parameters")?,
    }))
}

fn tools(fields: &Fields) -> Result<Option<Vec<Tool>>, Refusal> {
    let tools = list(fields, "tools")?.map(|tools| tools.iter().map(Tool::read).collect());
    tools.transpose()
}

fn memory(fields: &Fields) -> Result<Option<Memory>, Refusal> {
    let memory = fields.get("memory").filter(|value| !value.is_null());
    memory.map(Memory::read).transpose()
}

impl Agent {
    /// The agent that `body` describes.
    ///
    /// # Errors
    ///
    /// Something is missing, or is nothing that Edgewit has.
    pub fn read(body: &Value, now: i64) -> Result<Self, Refusal> {
        let fields = object(body, "agent")?;
        unsupported(fields, &UNSUPPORTED)?;
        let name = text(fields, "name")?.ok_or_else(|| Refusal::bad("Agent name can't be null"));
        let agent = Self {
            llm: llm(fields)?,
            tools: tools(fields)?,
            memory: memory(fields)?,
            name: name?,
            kind: text(fields, "type")?.unwrap_or_default(),
            description: text(fields, "description")?,
            parameters: texts(fields, "parameters")?,
            app_type: text(fields, "app_type")?,
            created_time: now,
            last_updated_time: now,
        };
        agent.check()?;
        Ok(agent)
    }

    /// Changes what `body` has.
    ///
    /// # Errors
    ///
    /// The agent could not be used as it would be then, or would be of another type.
    pub fn update(&mut self, body: &Value, now: i64) -> Result<(), Refusal> {
        let fields = object(body, "agent")?;
        unsupported(fields, &UNSUPPORTED)?;
        if text(fields, "type")?.is_some_and(|kind| !kind.eq_ignore_ascii_case(&self.kind)) {
            return Err(Refusal::bad("Agent type cannot be updated"));
        }
        if let Some(name) = text(fields, "name")? {
            self.name = name;
        }
        self.description = text(fields, "description")?.or(self.description.take());
        self.llm = llm(fields)?.or(self.llm.take());
        self.tools = tools(fields)?.or(self.tools.take());
        self.parameters = texts(fields, "parameters")?.or(self.parameters.take());
        self.memory = memory(fields)?.or(self.memory.take());
        self.app_type = text(fields, "app_type")?.or(self.app_type.take());
        self.last_updated_time = now;
        self.check()
    }

    fn check(&self) -> Result<(), Refusal> {
        if self.name.trim().is_empty() || self.name.chars().count() > MAX_NAME {
            return Err(Refusal::bad(format!(
                "Agent name cannot be empty or exceed max length of {MAX_NAME} characters"
            )));
        }
        if self.kind.is_empty() {
            return Err(Refusal::bad("Agent type can't be null"));
        }
        if matches!(self.kind()?, Kind::Conversational | Kind::Planning) {
            self.llm()?;
        }
        let mut names = HashSet::new();
        if !self.tools().iter().all(|tool| names.insert(tool.name())) {
            let reason = "Duplicate tool defined in agent configuration";
            return Err(Refusal::bad(reason));
        }
        let interface = self
            .parameters
            .as_ref()
            .and_then(|parameters| parameters.get(INTERFACE));
        if interface.is_some_and(|name| !is_interface(name)) {
            return Err(Refusal::bad("Invalid _llm_interface"));
        }
        Ok(())
    }

    /// What it does with its tools.
    ///
    /// # Errors
    ///
    /// There are no such agents.
    pub fn kind(&self) -> Result<Kind, Refusal> {
        Kind::read(&self.kind)
    }

    /// The model of an agent that needs one.
    ///
    /// # Errors
    ///
    /// There is none.
    pub fn llm(&self) -> Result<&Llm, Refusal> {
        let missing = "We need model information for the conversational agent type";
        self.llm.as_ref().ok_or_else(|| Refusal::bad(missing))
    }

    /// The agent that does the steps of this one, when it plans and names no other.
    #[must_use]
    pub fn executor(&self) -> Option<Self> {
        let is_named = |parameters: &Texts| parameters.contains_key(EXECUTOR);
        let is_planning = self.kind().is_ok_and(|kind| kind == Kind::Planning);
        let is_wanted = is_planning && !self.parameters.as_ref().is_some_and(is_named);
        is_wanted.then(|| Self {
            name: format!("{} (ReAct)", self.name),
            kind: "CONVERSATIONAL".to_owned(),
            description: Some(format!(
                "Execution Agent for Plan Execute Reflect - {}",
                self.name
            )),
            ..self.clone()
        })
    }

    #[must_use]
    pub fn tools(&self) -> &[Tool] {
        self.tools.as_deref().unwrap_or_default()
    }

    /// The agent as the API shows it.
    #[must_use]
    pub fn show(&self) -> Value {
        let mut shown = json!(self);
        shown["is_hidden"] = false.into();
        shown
    }
}

/// What `body`, a request to run an agent or a tool, gives it.
///
/// # Errors
///
/// It gives nothing, or something else than `parameters`.
pub fn given(body: &Value) -> Result<Texts, Refusal> {
    let fields = object(body, "agent input")?;
    unsupported(fields, &["input"])?;
    texts(fields, "parameters")?.ok_or_else(|| Refusal::bad("Agent input data can not be empty."))
}

/// Whether `name` is one of the [`INTERFACES`].
#[must_use]
pub fn is_interface(name: &str) -> bool {
    let name = name.trim();
    INTERFACES
        .iter()
        .any(|known| known.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests;
