//! Models: a name and a version for what a connector reaches.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    Refusal,
    connector::Connector,
    fields::{Fields, flag, object, text, unsupported},
};

/// What would change the answers of a model or who gets them, and is not followed.
const UNSUPPORTED: &[&str] = &["guardrails", "rate_limiter", "interface", "is_hidden"];

/// The functions that a model with content of its own has; Edgewit has no such models.
const LOCAL: &[&str] = &[
    "KMEANS",
    "LINEAR_REGRESSION",
    "LOGISTIC_REGRESSION",
    "QUESTION_ANSWERING",
    "SPARSE_ENCODING",
    "SPARSE_TOKENIZE",
    "TEXT_EMBEDDING",
    "TEXT_SIMILARITY",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum State {
    Registered,
    Deployed,
    Undeployed,
}

/// A model as it is kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Model {
    pub name: String,
    pub model_group_id: String,
    /// Its number in the group.
    pub model_version: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub model_state: State,
    /// What the model makes, such as embeddings with so many numbers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_config: Option<Map<String, Value>>,
    /// Whether a call deploys it, when the model says so itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_deploy: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_enabled: Option<bool>,
    pub created_time: i64,
    pub last_updated_time: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_deployed_time: Option<i64>,
    /// The nodes it was deployed on.
    #[serde(default)]
    pub nodes: Vec<String>,
    #[serde(flatten)]
    pub source: Source,
}

/// Where a model has its connector.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// A connector that several models can share.
    ConnectorId(String),
    /// One of its own.
    Connector(Box<Connector>),
}

/// A request to register a model.
#[derive(Debug)]
pub struct Registration {
    /// The id it asks for.
    pub id: Option<String>,
    pub group: Option<String>,
    pub name: String,
    pub description: Option<String>,
    pub config: Option<Map<String, Value>>,
    pub auto_deploy: Option<bool>,
    pub is_enabled: Option<bool>,
    pub source: Source,
}

impl Registration {
    /// The model that `body` describes.
    ///
    /// # Errors
    ///
    /// Something is missing or cannot be used, or it is a model with content of its own.
    pub fn read(body: &Value) -> Result<Self, Refusal> {
        let fields = object(body, "model")?;
        let function = text(fields, "function_name")?.map(|name| name.to_uppercase());
        let is_remote = function.as_deref() == Some("REMOTE");
        if let Some(other) = function.as_deref().filter(|_| !is_remote) {
            return Err(Refusal::bad(if LOCAL.contains(&other) {
                format!(
                    "[function_name] {other} is not supported by Edgewit, which runs models with [remote]"
                )
            } else {
                "Wrong function name".to_owned()
            }));
        }
        let name = text(fields, "name")?.ok_or_else(|| Refusal::bad("model name is null"))?;
        if !is_remote {
            return Err(Refusal::bad(
                if fields.get("model_format").is_none_or(Value::is_null) {
                    "model format is null"
                } else {
                    "Edgewit has no pretrained models and runs none of its own: use [function_name] [remote] with a \
                     connector"
                },
            ));
        }
        unsupported(fields, UNSUPPORTED)?;
        let source = match (text(fields, "connector_id")?, fields.get("connector")) {
            (Some(id), _) => Source::ConnectorId(id),
            (None, Some(connector)) if !connector.is_null() => {
                Source::Connector(Box::new(Connector::read(connector)?))
            }
            _ => {
                return Err(Refusal::bad(
                    "You must provide connector content when creating a remote model without connector id!",
                ));
            }
        };
        Ok(Self {
            id: text(fields, "model_id")?,
            group: text(fields, "model_group_id")?,
            name,
            description: text(fields, "description")?,
            config: config(fields, None)?,
            auto_deploy: auto_deploy(fields)?,
            is_enabled: flag(fields, "is_enabled")?,
            source,
        })
    }
}

/// `model_config`, laid over `known`.
fn config(
    fields: &Fields,
    known: Option<&Map<String, Value>>,
) -> Result<Option<Map<String, Value>>, Refusal> {
    let Some(value) = fields.get("model_config").filter(|value| !value.is_null()) else {
        return Ok(known.cloned());
    };
    let mut config = known.cloned().unwrap_or_default();
    config.extend(object(value, "model_config")?.clone());
    let has = |name: &str| config.get(name).is_some_and(|value| !value.is_null());
    if !has("model_type") {
        return Err(Refusal::bad("model type is null"));
    }
    let is_embedding = config["model_type"]
        .as_str()
        .is_some_and(|kind| kind.eq_ignore_ascii_case("text_embedding"));
    if is_embedding {
        for (is_there, what) in [
            (
                has("embedding_dimension"),
                "Embedding dimension must be provided",
            ),
            (has("framework_type"), "Framework type must be provided"),
            (
                config
                    .get("additional_config")
                    .and_then(|more| more.get("space_type"))
                    .is_some(),
                "Space type must be provided in additional_config",
            ),
        ] {
            if !is_there {
                return Err(Refusal::bad(format!(
                    "{what} for remote text embedding model"
                )));
            }
        }
    }
    if let Some(Value::String(name)) = config.get_mut("framework_type") {
        *name = name.to_uppercase();
    }
    Ok(Some(config))
}

fn auto_deploy(fields: &Fields) -> Result<Option<bool>, Refusal> {
    match fields
        .get("deploy_setting")
        .filter(|value| !value.is_null())
    {
        Some(value) => {
            let setting = object(value, "deploy_setting")?;
            unsupported(setting, &["model_ttl_minutes", "model_ttl_hours"])?;
            flag(setting, "is_auto_deploy_enabled")
        }
        None => Ok(None),
    }
}

impl Model {
    /// The model that `wanted` describes, as number `version` of the group.
    #[must_use]
    pub fn new(wanted: Registration, group: String, version: u64, now: i64) -> Self {
        Self {
            name: wanted.name,
            model_group_id: group,
            model_version: version,
            description: wanted.description,
            model_state: State::Registered,
            model_config: wanted.config,
            auto_deploy: wanted.auto_deploy,
            is_enabled: wanted.is_enabled,
            created_time: now,
            last_updated_time: now,
            last_deployed_time: None,
            nodes: Vec::new(),
            source: wanted.source,
        }
    }

    /// Changes what `body` names. Its group is changed by the caller, who knows the others.
    ///
    /// # Errors
    ///
    /// Something cannot be used, or it names a connector the other way than the model has it.
    pub fn update(&mut self, body: &Value, now: i64) -> Result<(), Refusal> {
        let fields = object(body, "model")?;
        unsupported(fields, UNSUPPORTED)?;
        let connector = fields.get("connector").filter(|value| !value.is_null());
        match (&mut self.source, text(fields, "connector_id")?, connector) {
            (_, None, None) => {}
            (Source::ConnectorId(id), Some(new), None) => *id = new,
            (Source::Connector(own), None, Some(changes)) => own.update(changes)?,
            (_, Some(_), Some(_)) => {
                return Err(Refusal::status(
                    400,
                    "Model cannot have both stand-alone connector and internal connector. Please check your update \
                     input body.",
                ));
            }
            (Source::Connector(_), Some(_), None) => {
                return Err(Refusal::status(
                    400,
                    "This remote does not have a connector_id field, maybe it uses an internal connector.",
                ));
            }
            (Source::ConnectorId(id), None, Some(_)) => {
                return Err(Refusal::status(
                    400,
                    format!("The model has no connector of its own: change the connector [{id}]"),
                ));
            }
        }
        if let Some(name) = text(fields, "name")? {
            self.name = name;
        }
        if let Some(description) = text(fields, "description")? {
            self.description = Some(description);
        }
        self.model_config = config(fields, self.model_config.as_ref())?;
        self.is_enabled = flag(fields, "is_enabled")?.or(self.is_enabled);
        self.auto_deploy = auto_deploy(fields)?.or(self.auto_deploy);
        self.last_updated_time = now;
        Ok(())
    }

    /// Notes that the model runs on `node`.
    pub fn deploy(&mut self, node: &str, now: i64) {
        self.model_state = State::Deployed;
        self.nodes = vec![node.to_owned()];
        self.last_deployed_time = Some(now);
        self.last_updated_time = now;
    }

    /// Notes that the model runs nowhere, and says whether it did run.
    pub fn undeploy(&mut self, now: i64) -> bool {
        if self.model_state != State::Deployed {
            return false;
        }
        self.model_state = State::Undeployed;
        self.nodes.clear();
        self.last_updated_time = now;
        true
    }

    /// Refuses a call of the model `id` that may not be: it is turned off, or waits to be deployed. `auto` says whether
    /// a call deploys the models that say nothing about it.
    ///
    /// # Errors
    ///
    /// 403 when it is turned off, 400 when it has to be deployed first.
    pub fn check_call(&self, id: &str, auto: bool) -> Result<(), Refusal> {
        if self.is_enabled == Some(false) {
            return Err(Refusal::status(403, "Model is disabled."));
        }
        if self.model_state != State::Deployed && !self.auto_deploy.unwrap_or(auto) {
            return Err(Refusal::bad(format!(
                "Auto deployment disabled for this model, please deploy model first Model ID: {id}"
            )));
        }
        Ok(())
    }

    /// The model as the API shows it.
    #[must_use]
    pub fn show(&self) -> Value {
        let mut shown = json!(self);
        shown["algorithm"] = json!("REMOTE");
        shown["model_version"] = json!(self.model_version.to_string());
        shown["is_hidden"] = json!(false);
        if let Source::Connector(connector) = &self.source {
            shown["connector"] = connector.show();
        }
        if let Some(is_enabled) = self.auto_deploy {
            shown["deploy_setting"] =
                json!({"is_auto_deploy_enabled": is_enabled, "model_ttl_minutes": -1});
        }
        let count = self.nodes.len();
        if self.last_deployed_time.is_some() {
            shown["auto_redeploy_retry_times"] = json!(0);
            shown["planning_worker_node_count"] = json!(count);
            shown["current_worker_node_count"] = json!(count);
            shown["deploy_to_all_nodes"] = json!(true);
        }
        if count > 0 {
            shown["planning_worker_nodes"] = json!(self.nodes);
        }
        if let Some(fields) = shown.as_object_mut() {
            fields.remove("nodes");
            fields.remove("auto_deploy");
        }
        shown
    }
}

#[cfg(test)]
mod tests;
