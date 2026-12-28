//! What a step asks the API for, and what it brings.

use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::{Refusal, inputs::Sources, state::Resource, steps::Step, time, workflow::Texts};

type Fields = Map<String, Value>;

const MODELS: [&str; 3] = ["_plugins", "_ml", "models"];
const AGENTS: [&str; 3] = ["_plugins", "_ml", "agents"];
const CONNECTORS: [&str; 3] = ["_plugins", "_ml", "connectors"];
const GROUPS: [&str; 3] = ["_plugins", "_ml", "model_groups"];

/// A request to the API of the cluster.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub method: &'static str,
    /// The parts of the path, as they are before they are encoded.
    pub path: Vec<String>,
    pub query: Vec<(&'static str, String)>,
    pub body: Option<Value>,
}

/// What the answer to a request brings.
#[derive(Debug, Clone, PartialEq)]
pub enum Brings {
    /// These outputs, whatever it says.
    Outputs(Fields),
    /// The id that has this name in it, and its `status` as the second output.
    Id(&'static str, Option<&'static str>),
    /// The id of a task that ends later, which has the id of a model.
    Task,
}

/// What a step does.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Ask(Request, Brings),
    /// It changes those of these settings of an index that are different.
    Settings(String, Fields),
    /// It asks for nothing, and has these outputs after a while.
    Rest(Duration, Fields),
}

impl Request {
    fn new(method: &'static str, start: &[&str], rest: &[&str]) -> Self {
        let path = start.iter().chain(rest);
        Self {
            method,
            path: path.map(|part| (*part).to_owned()).collect(),
            query: Vec::new(),
            body: None,
        }
    }

    fn with(mut self, body: impl Into<Value>) -> Self {
        self.body = Some(body.into());
        self
    }
}

/// The text `name`; one that is missing is empty.
fn text(inputs: &Fields, name: &str) -> String {
    match inputs.get(name) {
        Some(Value::String(text)) => text.clone(),
        Some(value) => value.to_string(),
        None => String::new(),
    }
}

fn outputs(name: &str, value: impl Into<Value>) -> Brings {
    Brings::Outputs(Fields::from_iter([(name.to_owned(), value.into())]))
}

/// The JSON in the input `name`, nothing when it is empty.
fn parsed(inputs: &Fields, name: &str) -> Result<Option<Value>, Refusal> {
    let kept = text(inputs, name);
    if kept.trim().is_empty() {
        return Ok(None);
    }
    let parsed = serde_json::from_str(&kept);
    parsed
        .map(Some)
        .map_err(|error| Refusal::bad(format!("Failed to parse the JSON in [{name}]: {error}")))
}

/// Makes lists out of the texts in `value` that have one, which is how parameters bring lists.
fn unpack(value: &mut Value) {
    match value {
        Value::String(text) => {
            if let Ok(list @ Value::Array(_)) = serde_json::from_str(text) {
                *value = list;
            }
        }
        Value::Array(list) => list.iter_mut().for_each(unpack),
        Value::Object(fields) => fields.values_mut().for_each(unpack),
        _ => {}
    }
}

fn number(value: &mut Value) {
    if let Some(number) = value.as_str().and_then(|text| text.parse::<i64>().ok()) {
        *value = number.into();
    }
}

/// `PUT` for the pipeline that `inputs` describe.
fn pipeline(start: &[&str], inputs: &Fields) -> Result<Act, Refusal> {
    let id = text(inputs, "pipeline_id");
    let mut body = parsed(inputs, "configurations")?.unwrap_or_else(|| json!({}));
    unpack(&mut body);
    let request = Request::new("PUT", start, &[&id]).with(body);
    Ok(Act::Ask(request, outputs("pipeline_id", id)))
}

/// The settings in the configuration of an index, with their whole names.
fn settings(inputs: &Fields) -> Result<Act, Refusal> {
    fn flat(prefix: &str, value: &Value, into: &mut Fields) {
        let Value::Object(fields) = value else {
            into.insert(prefix.to_owned(), value.clone());
            return;
        };
        for (name, value) in fields {
            flat(&format!("{prefix}.{name}"), value, into);
        }
    }
    let index = text(inputs, "index_name");
    let failed = |why: &str| {
        let reason = format!("Failed to update index settings for index {index}, {why}");
        Refusal::bad(reason)
    };
    let body = parsed(inputs, "configurations")?;
    let body = body.ok_or_else(|| failed("index configuration is not given"))?;
    let settings = body.get("settings").and_then(Value::as_object);
    let settings =
        settings.ok_or_else(|| failed("settings are not found in the index configuration"))?;
    let mut whole = Fields::new();
    for (name, value) in settings {
        let name = name.strip_prefix("index.").unwrap_or(name);
        let name = if name == "index" {
            name.to_owned()
        } else {
            format!("index.{name}")
        };
        flat(&name, value, &mut whole);
    }
    Ok(Act::Settings(index, whole))
}

/// Those of `wanted` that `current`, the flat settings of the index `index`, has otherwise.
///
/// # Errors
///
/// It has all of them.
pub fn different(index: &str, wanted: Fields, current: &Value) -> Result<Fields, Refusal> {
    let has = |name: &str, value: &Value| {
        let kept = current.get(name);
        kept.is_some_and(|kept| crate::workflow::text(kept) == crate::workflow::text(value))
    };
    let wanted = wanted.into_iter().filter(|(name, value)| !has(name, value));
    let wanted: Fields = wanted.collect();
    if wanted.is_empty() {
        return Err(Refusal::bad(format!(
            "Failed to update index settings for index {index}, no settings have been updated"
        )));
    }
    Ok(wanted)
}

fn reindex(inputs: &Fields) -> Act {
    let (source, dest) = (
        text(inputs, "source_index"),
        text(inputs, "destination_index"),
    );
    let sources: Vec<&str> = source.split(',').map(str::trim).collect();
    let mut body = json!({"source": {"index": sources}, "dest": {"index": dest}});
    if let Some(most) = inputs.get("max_docs") {
        body["max_docs"] = most.clone();
        number(&mut body["max_docs"]);
    }
    let mut request = Request::new("POST", &["_reindex"], &[]).with(body);
    for name in ["refresh", "requests_per_second", "require_alias", "slices"] {
        if inputs.contains_key(name) {
            request.query.push((name, text(inputs, name)));
        }
    }
    let brings = json!({"destination_index": dest, "source_index": source});
    Act::Ask(request, outputs("reindex", brings))
}

/// The registration of a model; `is_local` when it runs inside the cluster.
fn model(mut inputs: Fields, is_local: bool, function: Option<&str>) -> Result<Act, Refusal> {
    let mut request = Request::new("POST", &MODELS, &["_register"]);
    if inputs
        .remove("deploy")
        .is_some_and(|deploy| is_true(&deploy))
    {
        request.query.push(("deploy", "true".into()));
    }
    if let Some(function) = function {
        let name = "function_name".to_owned();
        inputs.entry(name).or_insert_with(|| function.into());
    }
    if let Some(interface) = parsed(&inputs, "interface")? {
        inputs.insert("interface".to_owned(), interface);
    }
    let mut config = match inputs.remove("model_config") {
        Some(Value::Object(config)) => config,
        _ => Fields::new(),
    };
    for name in [
        "model_type",
        "embedding_dimension",
        "framework_type",
        "all_config",
    ] {
        if let Some(value) = inputs.remove(name) {
            config.insert(name.to_owned(), value);
        }
    }
    if let Some(dimension) = config.get_mut("embedding_dimension") {
        number(dimension);
    }
    if !config.is_empty() {
        inputs.insert("model_config".to_owned(), config.into());
    }
    let brings = if is_local {
        Brings::Task
    } else {
        Brings::Id("model_id", Some("register_model_status"))
    };
    Ok(Act::Ask(request.with(inputs), brings))
}

fn is_true(value: &Value) -> bool {
    value == true || value == "true"
}

/// A tool as the agents that use it have it. The ids that it takes from other nodes are parameters.
fn tool(mut inputs: Fields, sources: &Sources) -> Fields {
    let mut parameters = match inputs.remove("parameters") {
        Some(Value::Object(parameters)) => parameters,
        _ => Fields::new(),
    };
    for name in ["connector_id", "model_id", "agent_id"] {
        if let Some(id) = sources.taken(name) {
            parameters.entry(name.to_owned()).or_insert(id);
        }
    }
    inputs.insert("parameters".to_owned(), parameters.into());
    Fields::from_iter([("tools".to_owned(), inputs.into())])
}

/// The registration of an agent.
fn agent(mut inputs: Fields, sources: &Sources) -> Result<Act, Refusal> {
    inputs.remove("tools_order");
    for name in ["llm", "model", "context_management"] {
        if let Some(value) = parsed(&inputs, name)? {
            inputs.insert(name.to_owned(), value);
        }
    }
    if let Some(id) = sources.taken("model_id") {
        let llm = inputs.entry("llm").or_insert_with(|| json!({}));
        if let Some(llm) = llm.as_object_mut() {
            llm.entry("model_id").or_insert(id);
        }
    }
    if let Some(size) = inputs
        .get_mut("memory")
        .and_then(|memory| memory.get_mut("window_size"))
    {
        number(size);
    }
    let request = Request::new("POST", &AGENTS, &["_register"]).with(inputs);
    Ok(Act::Ask(request, Brings::Id("agent_id", None)))
}

/// A request about the thing whose id is the input `name`, which is also its output.
fn about(
    method: &'static str,
    start: &[&str],
    (inputs, name): (&Fields, &str),
    rest: &[&str],
) -> (Request, Brings) {
    let id = text(inputs, name);
    let path: Vec<&str> = [id.as_str()]
        .into_iter()
        .chain(rest.iter().copied())
        .collect();
    (
        Request::new(method, start, &path),
        outputs(name, id.clone()),
    )
}

/// What `step` does for the node of `sources`.
///
/// # Errors
///
/// It lacks something, or gets what it cannot read.
pub fn act(step: &Step, sources: &Sources) -> Result<Act, Refusal> {
    let mut inputs = sources.gather(step)?;
    let deletes = |start: &[&str], name: &str| {
        let (request, brings) = about("DELETE", start, (&inputs, name), &[]);
        Act::Ask(request, brings)
    };
    Ok(match step.name {
        "create_index" => {
            let (mut request, brings) = about("PUT", &[], (&inputs, "index_name"), &[]);
            request.body = parsed(&inputs, "configurations")?;
            Act::Ask(request, brings)
        }
        "update_index" => settings(&inputs)?,
        "reindex" => reindex(&inputs),
        "create_ingest_pipeline" | "update_ingest_pipeline" => {
            pipeline(&["_ingest", "pipeline"], &inputs)?
        }
        "create_search_pipeline" | "update_search_pipeline" => {
            pipeline(&["_search", "pipeline"], &inputs)?
        }
        "create_connector" => {
            let request = Request::new("POST", &CONNECTORS, &["_create"]).with(inputs);
            Act::Ask(request, Brings::Id("connector_id", None))
        }
        "register_model_group" => {
            let request = Request::new("POST", &GROUPS, &["_register"]).with(inputs);
            Act::Ask(
                request,
                Brings::Id("model_group_id", Some("model_group_status")),
            )
        }
        "register_remote_model" => model(inputs, false, Some("remote"))?,
        "register_local_sparse_encoding_model" => model(inputs, true, Some("SPARSE_ENCODING"))?,
        "register_local_custom_model" | "register_local_pretrained_model" => {
            model(inputs, true, None)?
        }
        "deploy_model" => {
            let (request, _) = about("POST", &MODELS, (&inputs, "model_id"), &["_deploy"]);
            Act::Ask(request, Brings::Task)
        }
        "undeploy_model" => {
            let (request, _) = about("POST", &MODELS, (&inputs, "model_id"), &["_undeploy"]);
            Act::Ask(request, outputs("success", true))
        }
        "delete_model" => deletes(&MODELS, "model_id"),
        "delete_connector" => deletes(&CONNECTORS, "connector_id"),
        "delete_agent" => deletes(&AGENTS, "agent_id"),
        "register_agent" => agent(inputs, sources)?,
        "create_tool" => Act::Rest(Duration::ZERO, tool(inputs, sources)),
        _ => {
            let delay = inputs.remove("delay");
            let delay = delay.map(|delay| time::parse(&crate::workflow::text(&delay)?, "delay"));
            Act::Rest(delay.transpose()?.unwrap_or_default(), Fields::new())
        }
    })
}

/// What removes what the step of `resource` did, or nothing when it stays, as the groups of models do.
#[must_use]
pub fn undo(resource: &Resource) -> Option<Request> {
    let id = resource.resource_id.as_str();
    let (method, start, rest): (_, &[&str], &[&str]) = match resource.workflow_step_name.as_str() {
        "create_connector" => ("DELETE", &CONNECTORS, &[id]),
        "register_agent" => ("DELETE", &AGENTS, &[id]),
        "deploy_model" => ("POST", &MODELS, &[id, "_undeploy"]),
        "create_ingest_pipeline" => ("DELETE", &["_ingest", "pipeline"], &[id]),
        "create_search_pipeline" => ("DELETE", &["_search", "pipeline"], &[id]),
        "create_index" => ("DELETE", &[], &[id]),
        name if name.starts_with("register_") && name != "register_model_group" => {
            ("DELETE", &MODELS, &[id])
        }
        _ => return None,
    };
    Some(Request::new(method, start, rest))
}

/// Whether removing what `resource` is loses more than a definition, so that the request has to name it.
#[must_use]
pub fn is_guarded(resource: &Resource) -> bool {
    matches!(
        resource.workflow_step_name.as_str(),
        "create_index" | "create_ingest_pipeline" | "create_search_pipeline"
    )
}

/// What the outputs of the step `name` were whose `resource` is kept: a changed template does not do it again.
#[must_use]
pub fn kept(resource: &Resource) -> Fields {
    let id = resource.resource_id.clone().into();
    Fields::from_iter([(resource.resource_type.clone(), id)])
}

/// Texts that a request brings to fill in, from its body and its parameters.
///
/// # Errors
///
/// One is there twice, or the body has something else than texts.
pub fn params(given: Texts, body: Option<&Value>) -> Result<Texts, Refusal> {
    let mut params = given;
    let Some(body) = body else {
        return Ok(params);
    };
    let Value::Object(body) = body else {
        return Err(Refusal::bad("Request body parsing failed"));
    };
    for (name, value) in body {
        if params.contains_key(name) {
            return Err(Refusal::bad(format!("Duplicate key {name}")));
        }
        let Value::String(text) = value else {
            return Err(Refusal::bad("Request body fields must have string values"));
        };
        params.insert(name.clone(), text.clone());
    }
    Ok(params)
}

#[cfg(test)]
mod tests;
