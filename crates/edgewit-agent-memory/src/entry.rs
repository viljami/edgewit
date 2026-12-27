//! What is added to a container: something that was said, or data of an agent.

use edgewit_ml::{
    Refusal,
    fields::{Fields, flag, list, object, text, texts},
};
use serde_json::{Map, Value, json};

use crate::{
    CONTAINER, CREATED, NAMESPACE, OWNER, SESSION, TAGS, UPDATED, Words,
    config::Config,
    read::{map, number},
};

/// A message of a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    role: String,
    /// Its parts, such as `{"type": "text", "text": "..."}`.
    content: Vec<Value>,
}

impl Message {
    fn read(value: &Value) -> Result<Self, Refusal> {
        let fields = object(value, "messages")?;
        let (role, content) = (text(fields, "role")?, list(fields, "content")?);
        let (Some(role), Some(content)) = (role, content) else {
            return Err(Refusal::bad("Message must have role and content"));
        };
        for part in content {
            object(part, "content")?;
        }
        Ok(Self {
            role,
            content: content.to_vec(),
        })
    }

    /// What a user says.
    pub(crate) fn of_user(text: &str) -> Self {
        Self {
            role: "user".to_owned(),
            content: vec![json!({"text": text, "type": "text"})],
        }
    }

    fn show(&self) -> Value {
        json!({"role": self.role, "content": self.content})
    }

    /// The message as a model reads it: first who speaks.
    fn write(&self) -> String {
        let (role, content) = (json!(self.role), json!(self.content));
        format!("{{\"role\":{role},\"content\":{content}}}")
    }
}

/// The messages as a model reads them.
pub(crate) fn write<'a>(messages: impl Iterator<Item = &'a Message>) -> String {
    let messages: Vec<_> = messages.map(Message::write).collect();
    format!("[{}]", messages.join(","))
}

/// What is added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub messages: Vec<Message>,
    /// What it belongs to, such as a user and a conversation.
    pub namespace: Words,
    /// Whether the container is to learn from it.
    pub infer: bool,
    pub tags: Words,
    /// Whether it was said, and is not data.
    is_said: bool,
    parameters: Fields,
    /// The fields that are only kept.
    rest: Fields,
}

impl Entry {
    /// What `body` adds.
    ///
    /// # Errors
    ///
    /// Something in it cannot be used.
    pub fn read(body: &Value) -> Result<Self, Refusal> {
        let fields = object(body, "memories")?;
        let messages = list(fields, "messages")?.unwrap_or_default().iter();
        let messages = messages.map(Message::read).collect::<Result<Vec<_>, _>>()?;
        let is_said = match text(fields, "payload_type")? {
            None => true,
            Some(name) if name.eq_ignore_ascii_case("conversational") => true,
            Some(name) if name.eq_ignore_ascii_case("data") => false,
            Some(name) => {
                return Err(Refusal::bad(format!(
                    "Invalid working memory type: {name}. Must be one of: CONVERSATIONAL, DATA"
                )));
            }
        };
        let mut rest = Map::new();
        let mut keep = |name: &str, value: Option<Value>| {
            if let Some(value) = value {
                rest.insert(name.to_owned(), value);
            }
        };
        keep("message_id", number(fields, "message_id")?.map(Value::from));
        for name in ["binary_data", "checkpoint_id"] {
            keep(name, text(fields, name)?.map(Value::from));
        }
        for name in ["structured_data", "structured_data_blob"] {
            keep(name, map(fields, name)?.map(Value::from));
        }
        let metadata = texts(fields, "metadata")?.filter(|metadata| !metadata.is_empty());
        keep("metadata", metadata.map(|metadata| json!(metadata)));
        let infer = flag(fields, "infer")?.unwrap_or_default();
        if infer && messages.is_empty() {
            return Err(Refusal::bad("No messages provided when inferring memory"));
        }
        if flag(fields, "pinned")?.is_some() {
            return Err(Refusal::status(400, crate::change::NO_PINNED_WORDS));
        }
        Ok(Self {
            messages,
            namespace: texts(fields, NAMESPACE)?.unwrap_or_default(),
            infer,
            tags: texts(fields, TAGS)?.unwrap_or_default(),
            is_said,
            parameters: map(fields, "parameters")?.unwrap_or_default(),
            rest,
        })
    }

    /// The conversation that it belongs to, if it names one.
    #[must_use]
    pub fn session(&self) -> Option<&str> {
        self.namespace.get(SESSION).map(String::as_str)
    }

    /// Whether it begins a conversation in a container that works as `config` says.
    #[must_use]
    pub fn begins_session(&self, config: &Config) -> bool {
        self.session().is_none() && self.is_said && !config.no_sessions && config.llm.is_some()
    }

    /// `config` with what this names for reading the answers of models.
    #[must_use]
    pub fn configure(&self, mut config: Config) -> Config {
        config.parameters.extend(self.parameters.clone());
        config
    }

    /// The document of its conversation in the container `container`.
    #[must_use]
    pub fn session_document(
        &self,
        container: &str,
        owner: Option<&str>,
        summary: Option<&str>,
        now: i64,
    ) -> Value {
        let mut document = json!({CONTAINER: container, CREATED: now, UPDATED: now});
        if !self.namespace.is_empty() {
            document[NAMESPACE] = json!(self.namespace);
        }
        if let Some(summary) = summary {
            document["summary"] = summary.into();
        }
        if let Some(owner) = owner {
            document[OWNER] = owner.into();
        }
        document
    }

    /// The document that keeps it in the container `container`.
    #[must_use]
    pub fn document(&self, container: &str, owner: Option<&str>, now: i64) -> Value {
        let mut document = self.rest.clone();
        let mut put = |name: &str, value: Value| document.insert(name.to_owned(), value);
        put(CONTAINER, container.into());
        let kind = if self.is_said {
            "conversational"
        } else {
            "data"
        };
        put("payload_type", kind.into());
        if !self.messages.is_empty() {
            let messages = self.messages.iter().map(Message::show).collect();
            put("messages", messages);
        }
        if !self.namespace.is_empty() {
            put(NAMESPACE, json!(self.namespace));
            put("namespace_size", self.namespace.len().into());
        }
        if let Some(session) = self.session() {
            put(SESSION, session.into());
        }
        put("infer", self.infer.into());
        if !self.tags.is_empty() {
            put(TAGS, json!(self.tags));
        }
        if !self.parameters.is_empty() {
            put("parameters", self.parameters.clone().into());
        }
        if let Some(owner) = owner {
            put(OWNER, owner.into());
        }
        put(CREATED, now.into());
        put(UPDATED, now.into());
        document.into()
    }
}

/// The fields of a conversation that are kept as they come.
const KEPT: [&str; 3] = ["metadata", "agents", "additional_info"];

/// What a request to begin a conversation in the container `container` says: the id that it wants, and the document. What
/// has to be an object and is none is an empty one, as in OpenSearch.
///
/// # Errors
///
/// It is no object.
pub fn new_session(
    body: &Value,
    container: &str,
    owner: Option<&str>,
    now: i64,
) -> Result<(Option<String>, Value), Refusal> {
    let fields = object(body, "sessions")?;
    let mut document = json!({CONTAINER: container, CREATED: now, UPDATED: now});
    if let Ok(Some(summary)) = text(fields, "summary") {
        document["summary"] = summary.into();
    }
    for name in KEPT {
        if let Some(value) = fields.get(name) {
            document[name] = value.as_object().cloned().unwrap_or_default().into();
        }
    }
    if fields.contains_key(NAMESPACE) {
        let namespace = texts(fields, NAMESPACE).ok().flatten().unwrap_or_default();
        document[NAMESPACE] = json!(namespace);
    }
    if let Some(owner) = owner {
        document[OWNER] = owner.into();
    }
    let id = text(fields, SESSION).ok().flatten();
    Ok((id.filter(|id| !id.trim().is_empty()), document))
}

#[cfg(test)]
mod tests;
