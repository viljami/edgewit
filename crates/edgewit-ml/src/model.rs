//! Models: a name and a version for what a connector reaches, or for content that Edgewit runs itself.

mod trained;

use edgewit_learn::algorithm::Trained;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    Refusal,
    connector::Connector,
    fields::{Fields, flag, object, text, unsupported},
    limit::Limit,
    local::{self, Content, Function},
};

/// What would change the answers of a model or who gets them, and is not followed.
const UNSUPPORTED: &[&str] = &["guardrails", "interface", "is_hidden"];

/// The functions of models with content of their own that Edgewit does not run.
const LOCAL: &[&str] = &[
    "KMEANS",
    "LINEAR_REGRESSION",
    "LOGISTIC_REGRESSION",
    "QUESTION_ANSWERING",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum State {
    /// Its content is still to come.
    Registering,
    Registered,
    Deployed,
    Undeployed,
    DeployFailed,
    /// It learned from rows, and answers without being deployed.
    Trained,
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
    /// How often it may be called.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limiter: Option<Limit>,
    /// Whether it has a controller, once it had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_controller_enabled: Option<bool>,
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
    /// The model itself, which runs inside Edgewit.
    Content(Box<Content>),
    /// What an algorithm of ML Commons learned from rows.
    Trained(Box<Trained>),
}

impl Source {
    /// What a model with it does, in capitals; one behind a connector can do anything.
    #[must_use]
    pub const fn algorithm(&self) -> &'static str {
        match self {
            Self::Content(content) => content.function.name(),
            Self::Trained(trained) => trained.algorithm().name(),
            Self::ConnectorId(_) | Self::Connector(_) => "REMOTE",
        }
    }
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
    pub rate_limiter: Option<Limit>,
    pub source: Source,
}

impl Registration {
    /// The model that `body` describes.
    ///
    /// # Errors
    ///
    /// Something is missing or cannot be used, or it is a kind of model that Edgewit does not run.
    pub fn read(body: &Value) -> Result<Self, Refusal> {
        Self::with(body, Content::read)
    }

    /// The model that `body` describes, whose content comes in chunks.
    ///
    /// # Errors
    ///
    /// Something is missing or cannot be used, or it is a kind of model that Edgewit does not run.
    pub fn announced(body: &Value) -> Result<Self, Refusal> {
        let wanted = Self::with(body, Content::announced)?;
        if matches!(wanted.source, Source::Content(_)) {
            return Ok(wanted);
        }
        Err(Refusal::bad(
            "A model behind a connector has no content to send",
        ))
    }

    /// The model that `body` describes. One that Edgewit runs itself has the content that `content` reads.
    fn with(
        body: &Value,
        content: fn(&Fields, Function) -> Result<Content, Refusal>,
    ) -> Result<Self, Refusal> {
        let fields = object(body, "model")?;
        let function = text(fields, "function_name")?.map(|name| name.to_uppercase());
        let function = function.as_deref().unwrap_or(Function::default().name());
        let own = Function::named(function);
        if own.is_none() && function != "REMOTE" {
            return Err(Refusal::bad(if LOCAL.contains(&function) {
                format!("[function_name] {function} is not supported by Edgewit")
            } else {
                "Wrong function name".to_owned()
            }));
        }
        let name = text(fields, "name")?.ok_or_else(|| Refusal::bad("model name is null"))?;
        unsupported(fields, UNSUPPORTED)?;
        let source = match own {
            None => connected(fields)?,
            Some(own) => Source::Content(Box::new(content(fields, own)?)),
        };
        let is_there = |name: &str| fields.get(name).is_some_and(|value| !value.is_null());
        if own.is_some() && (is_there("connector") || is_there("connector_id")) {
            return Err(Refusal::bad(format!(
                "A connector or connector_id can only be used with function_name [REMOTE], but this request uses \
                 [{function}]."
            )));
        }
        Ok(Self {
            id: text(fields, "model_id")?,
            group: text(fields, "model_group_id")?,
            name,
            description: text(fields, "description")?,
            config: config(fields, None, &source)?,
            auto_deploy: auto_deploy(fields)?,
            is_enabled: flag(fields, "is_enabled")?,
            rate_limiter: limit(fields)?,
            source,
        })
    }
}

impl Registration {
    /// Takes what a repository says about the pretrained model that is wanted, whose archive is at `url`.
    ///
    /// # Errors
    ///
    /// It is a kind of model that Edgewit does not run, or something is missing.
    pub fn complete(&mut self, said: &Value, url: String) -> Result<(), Refusal> {
        let fields = object(said, "config.json")?;
        let function = match text(fields, "function_name")? {
            Some(function) => Some(function),
            None => text(fields, "model_task_type")?,
        };
        let name = function.unwrap_or_default().to_uppercase();
        let function = Function::named(&name).ok_or_else(|| {
            Refusal::bad(format!(
                "[function_name] {name} is not supported by Edgewit"
            ))
        })?;
        if let Source::Content(content) = &mut self.source {
            content.function = function;
        }
        self.config = config(fields, None, &self.source)?;
        if self.config.is_none() && function.needs_config() {
            return Err(Refusal::bad("model config is null"));
        }
        let Source::Content(content) = &mut self.source else {
            return Ok(());
        };
        content.url = Some(url);
        content.model_content_hash_value = text(fields, "model_content_hash_value")?;
        Ok(())
    }
}

/// The connector that `fields` name or describe.
fn connected(fields: &Fields) -> Result<Source, Refusal> {
    match (text(fields, "connector_id")?, fields.get("connector")) {
        (Some(id), _) => Ok(Source::ConnectorId(id)),
        (None, Some(connector)) if !connector.is_null() => {
            Ok(Source::Connector(Box::new(Connector::read(connector)?)))
        }
        _ => Err(Refusal::bad(
            "You must provide connector content when creating a remote model without connector id!",
        )),
    }
}

/// `model_config` of a model from `source`, laid over `known`.
fn config(
    fields: &Fields,
    known: Option<&Map<String, Value>>,
    source: &Source,
) -> Result<Option<Map<String, Value>>, Refusal> {
    let Some(value) = fields.get("model_config").filter(|value| !value.is_null()) else {
        return Ok(known.cloned());
    };
    let mut config = known.cloned().unwrap_or_default();
    config.extend(object(value, "model_config")?.clone());
    if let Source::Content(content) = source {
        return local::config(&Value::Object(config), content.function).map(Some);
    }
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

fn limit(fields: &Fields) -> Result<Option<Limit>, Refusal> {
    let value = fields.get("rate_limiter");
    let value = value.filter(|value| !value.is_null());
    value.map(Limit::read).transpose()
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
            rate_limiter: wanted.rate_limiter,
            is_controller_enabled: None,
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
        self.check_update()?;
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
            (Source::Content(_) | Source::Trained(_), ..) => {
                return Err(Refusal::status(
                    400,
                    "This model has no connector: it runs inside Edgewit",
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
        self.model_config = config(fields, self.model_config.as_ref(), &self.source)?;
        self.is_enabled = flag(fields, "is_enabled")?.or(self.is_enabled);
        self.auto_deploy = auto_deploy(fields)?.or(self.auto_deploy);
        if let Some(changes) = limit(fields)? {
            self.rate_limiter
                .get_or_insert_with(Limit::default)
                .update(changes);
        }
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
        if matches!(self.source, Source::Trained(_)) {
            return Ok(());
        }
        let is_deployed = self.model_state == State::Deployed;
        if matches!(self.source, Source::Content(_)) && !is_deployed {
            return Err(Refusal::bad(
                "Model not ready yet. Please deploy the model first.",
            ));
        }
        if !is_deployed && !self.auto_deploy.unwrap_or(auto) {
            return Err(Refusal::bad(format!(
                "Auto deployment disabled for this model, please deploy model first Model ID: {id}"
            )));
        }
        Ok(())
    }

    /// What the model does ([`Source::algorithm`]).
    #[must_use]
    pub const fn algorithm(&self) -> &'static str {
        self.source.algorithm()
    }

    /// The model as the API shows it.
    #[must_use]
    pub fn show(&self) -> Value {
        if let Source::Trained(_) = &self.source {
            return self.show_trained();
        }
        let mut shown = json!(self);
        shown["algorithm"] = json!(self.algorithm());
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
            if let Source::Content(content) = &self.source {
                fields.remove("content");
                content.show(fields);
                fields.insert("last_registered_time".to_owned(), json!(self.created_time));
            }
        }
        shown
    }
}

#[cfg(test)]
mod tests;
