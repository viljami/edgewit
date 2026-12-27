//! Connectors: where a model server is, how to sign in there, and what to ask it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Refusal,
    action::{Action, EXECUTE, PREDICT},
    client::ClientConfig,
    fields::{list, object, text, texts, unsupported},
    template::fill,
};

type Texts = BTreeMap<String, String>;

const PROTOCOLS: [&str; 5] = [
    "aws_sigv4",
    "http",
    "google_cloud",
    "mcp_sse",
    "mcp_streamable_http",
];

/// The protocol whose requests are signed for AWS.
const AWS: &str = PROTOCOLS[0];

/// A connector as it is kept.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connector {
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub protocol: String,
    pub parameters: Texts,
    /// Never shown.
    pub credential: Texts,
    pub actions: Vec<Action>,
    /// Missing in the connector inside a model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_time: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_updated_time: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_config: Option<ClientConfig>,
}

impl std::fmt::Debug for Connector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connector")
            .field("name", &self.name)
            .field("protocol", &self.protocol)
            .field("actions", &self.actions)
            .finish_non_exhaustive()
    }
}

/// What a request says of a connector; what it leaves out stays as it was.
#[derive(Default)]
struct Draft {
    name: Option<String>,
    version: Option<String>,
    description: Option<String>,
    protocol: Option<String>,
    parameters: Option<Texts>,
    credential: Option<Texts>,
    actions: Option<Vec<Action>>,
    client_config: Option<ClientConfig>,
}

impl Draft {
    fn read(body: &Value) -> Result<Self, Refusal> {
        let fields = object(body, "connector")?;
        unsupported(fields, &["batch_job_status"])?;
        let actions = list(fields, "actions")?
            .map(|actions| actions.iter().map(Action::read).collect())
            .transpose()?;
        let config = fields.get("client_config").filter(|value| !value.is_null());
        Ok(Self {
            name: text(fields, "name")?,
            version: text(fields, "version")?,
            description: text(fields, "description")?,
            protocol: text(fields, "protocol")?,
            parameters: texts(fields, "parameters")?,
            credential: texts(fields, "credential")?.filter(|credential| !credential.is_empty()),
            actions,
            client_config: config.map(ClientConfig::read).transpose()?,
        })
    }
}

/// How to sign a request for AWS.
#[derive(Clone, PartialEq, Eq)]
pub struct Aws {
    pub access_key: String,
    pub secret_key: String,
    pub session_token: Option<String>,
    pub service: String,
    pub region: String,
}

impl std::fmt::Debug for Aws {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Aws")
            .field("service", &self.service)
            .field("region", &self.region)
            .finish_non_exhaustive()
    }
}

impl Connector {
    /// The connector that `body` describes.
    ///
    /// # Errors
    ///
    /// Something is missing or cannot be used.
    pub fn read(body: &Value) -> Result<Self, Refusal> {
        let draft = Draft::read(body)?;
        let missing = |what: &str| Refusal::bad(format!("Connector {what}"));
        let name = draft.name.ok_or_else(|| missing("name is null"))?;
        let version = draft.version.ok_or_else(|| missing("version is null"))?;
        let protocol = draft.protocol.ok_or_else(|| missing("protocol is null"))?;
        let credential = draft
            .credential
            .ok_or_else(|| missing("credential is null or empty list"))?;
        let connector = Self {
            name,
            version,
            description: draft.description,
            protocol,
            parameters: draft.parameters.unwrap_or_default(),
            credential,
            actions: draft.actions.unwrap_or_default(),
            created_time: None,
            last_updated_time: None,
            client_config: draft.client_config,
        };
        connector.check()?;
        Ok(connector)
    }

    /// Changes what `body` names. Parameters are added to those there are; all else is replaced.
    ///
    /// # Errors
    ///
    /// Something cannot be used.
    pub fn update(&mut self, body: &Value) -> Result<(), Refusal> {
        let draft = Draft::read(body)?;
        let Self {
            name,
            version,
            description,
            protocol,
            parameters,
            credential,
            actions,
            ..
        } = self;
        *name = draft.name.unwrap_or_else(|| name.clone());
        *version = draft.version.unwrap_or_else(|| version.clone());
        *description = draft.description.or_else(|| description.take());
        *protocol = draft.protocol.unwrap_or_else(|| protocol.clone());
        parameters.extend(draft.parameters.unwrap_or_default());
        *credential = draft.credential.unwrap_or_else(|| credential.clone());
        *actions = draft.actions.unwrap_or_else(|| actions.clone());
        self.client_config = draft.client_config.or_else(|| self.client_config.take());
        self.check()
    }

    fn check(&self) -> Result<(), Refusal> {
        if !PROTOCOLS.contains(&self.protocol.as_str()) {
            return Err(Refusal::bad(format!(
                "Unsupported connector protocol. Please use one of [{}]",
                PROTOCOLS.join(", ")
            )));
        }
        if !matches!(self.protocol.as_str(), "http" | AWS) {
            return Err(Refusal::bad(format!(
                "The connector protocol [{}] is not supported by Edgewit",
                self.protocol
            )));
        }
        if self.actions.is_empty() {
            return Err(Refusal::bad("No actions configured for this connector"));
        }
        self.aws().map(|_| ())
    }

    /// How to sign its requests; `None` when they are not signed.
    ///
    /// # Errors
    ///
    /// The keys, the service or the region are missing.
    pub fn aws(&self) -> Result<Option<Aws>, Refusal> {
        if self.protocol != AWS {
            return Ok(None);
        }
        let key = |name: &str| self.credential.get(name).cloned();
        let either = |name: &str| self.parameters.get(name).cloned().or_else(|| key(name));
        let missing = |what: &str| Refusal::bad(format!("Missing {what}"));
        Ok(Some(Aws {
            access_key: key("access_key").ok_or_else(|| missing("credential"))?,
            secret_key: key("secret_key").ok_or_else(|| missing("credential"))?,
            session_token: key("session_token"),
            service: either("service_name").ok_or_else(|| missing("service name"))?,
            region: either("region").ok_or_else(|| missing("region"))?,
        }))
    }

    /// Where its actions send requests to, as far as its own parameters say.
    ///
    /// # Errors
    ///
    /// A parameter leads back to itself.
    pub fn urls(&self) -> Result<Vec<String>, Refusal> {
        let actions = self.actions.iter();
        actions
            .map(|action| fill(&action.url, "parameters", &self.parameters))
            .collect()
    }

    /// The action that `_predict` runs.
    ///
    /// # Errors
    ///
    /// It has none.
    pub fn predict(&self) -> Result<&Action, Refusal> {
        let mut actions = self.actions.iter();
        actions
            .find(|action| action.action_type == PREDICT)
            .ok_or_else(|| Refusal::bad(format!("no {PREDICT} action found")))
    }

    /// The connector for a tool, which runs the action for that.
    ///
    /// # Errors
    ///
    /// It has none.
    pub fn for_tool(&self) -> Result<Self, Refusal> {
        let found = self.actions.iter().find(|one| one.action_type == EXECUTE);
        let mut action = found
            .ok_or_else(|| Refusal::bad(format!("no {EXECUTE} action found")))?
            .clone();
        PREDICT.clone_into(&mut action.action_type);
        Ok(Self {
            actions: vec![action],
            ..self.clone()
        })
    }

    /// The connector as the API shows it: without its credential.
    #[must_use]
    pub fn show(&self) -> Value {
        let mut shown = json!(self);
        if let Some(fields) = shown.as_object_mut() {
            fields.remove("credential");
        }
        shown
    }
}

#[cfg(test)]
mod tests;
