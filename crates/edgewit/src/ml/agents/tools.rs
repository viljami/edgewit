//! The tools of agents.

use std::mem;

use axum::http::Method;
use edgewit_agents::{
    Params, call,
    fault::Fault,
    notes,
    output::Output,
    search::{self, Means, Search},
    texts,
};
use edgewit_ml::{Refusal, agent::Tool, pre::Input, tensor};
use serde_json::Value;

use super::{run::Run, searching::EXECUTE};
use crate::{error::OpenSearchError, ml::asked::allowed, sm_jobs::encode};

/// What a caller needs for tools that do not go through the API.
const CONNECTOR: &str = "cluster:admin/opensearch/ml/connectors/execute";

/// The indices of OpenSearch that are no indices here, and the API that searches what they have.
const KEPT: [(&str, &str); 3] = [
    (".plugins-ml-connector", "connectors"),
    (".plugins-ml-model", "models"),
    (".plugins-ml-model-group", "model_groups"),
];

/// The id in the parameter `name`; `what` names it when there is none.
pub(super) fn id<'a>(made: &'a Params, name: &str, what: &str) -> Result<&'a str, Refusal> {
    let id = made.get(name).filter(|id| !id.trim().is_empty());
    id.map(String::as_str)
        .ok_or_else(|| Refusal::bad(format!("{what} can't be null or empty")))
}

fn joined(names: &[String]) -> String {
    let names: Vec<String> = names.iter().map(|name| encode(name)).collect();
    names.join(",")
}

impl Run {
    /// What `tool` brings, which was `made` with parameters of the agent and is `given` some of its own. Notes are kept in
    /// those.
    pub(super) async fn tool(
        &self,
        tool: &Tool,
        made: &Params,
        given: &mut Params,
        depth: u32,
    ) -> Result<Output, Fault> {
        let read = call::read(tool, given);
        Ok(match tool.kind.as_str() {
            "ListIndexTool" => Output::Text(self.list(&read).await?),
            "IndexMappingTool" => Output::Text(self.mappings(&read).await?),
            "SearchIndexTool" => self.search(&read).await?,
            "VectorDBTool" => Output::Text(self.meaning(Means::Vectors, made, &read).await?),
            "NeuralSparseSearchTool" => {
                Output::Text(self.meaning(Means::Words, made, &read).await?)
            }
            "RAGTool" => self.answer(made, &read).await?,
            "MLModelTool" => self.told(made, &read).await?,
            "QueryPlanningTool" => self.planned(made, &read).await?,
            "ConnectorTool" => self.connector(made, read).await?,
            "AgentTool" => {
                let Ok(agent) = id(made, "agent_id", "") else {
                    return Err(Refusal::bad("Agent ID cannot be null or empty").into());
                };
                allowed(self.caller.as_deref(), EXECUTE).map_err(OpenSearchError::from)?;
                let parts = self.within(agent.to_owned(), read, depth + 1).await?;
                Output::Parts(parts)
            }
            "WriteToScratchPadTool" => {
                given.extend(read);
                Output::Text(notes::write(given)?)
            }
            "ReadFromScratchPadTool" => {
                given.extend(read);
                Output::Text(notes::read(given))
            }
            _ => return Err(Refusal::bad("Tool type not found").into()),
        })
    }

    /// What the model that `made` names answers to `read`.
    pub(super) async fn told(&self, made: &Params, read: &Params) -> Result<Output, Fault> {
        let model = id(made, "model_id", "Model ID")?;
        let field = made
            .get("response_field")
            .map_or("response", String::as_str);
        let mut answer = self.model(model, read).await?;
        Ok(match answer.remove(field) {
            Some(Value::String(text)) => Output::Text(text),
            Some(value) => Output::Value(value),
            None => Output::Text(Value::from(answer).to_string()),
        })
    }

    /// The indices with the names in `indices`, or all of them.
    async fn list(&self, read: &Params) -> Result<String, Fault> {
        let names = joined(&search::names(read, "indices"));
        let path = format!(
            "/_cat/indices/{names}?format=json&s=creation.date&h={}",
            texts::CAT
        );
        let path = path.replacen("/?", "?", 1);
        let rows = self.ask(Method::GET, &path, None).await?;
        let table = texts::indices(&rows);
        Ok(table.unwrap_or_else(|| texts::no_indices("indices", read.get("indices"))))
    }

    async fn mappings(&self, read: &Params) -> Result<String, Fault> {
        let names = search::names(read, "index");
        let nothing = || texts::no_indices("index", read.get("index"));
        if names.is_empty() {
            return Ok(nothing());
        }
        let path = format!("/{}", joined(&names));
        let found = self.ask(Method::GET, &path, None).await?;
        Ok(texts::mappings(&found).unwrap_or_else(nothing))
    }

    async fn found(&self, Search { index, body }: &Search) -> Result<Value, Fault> {
        let kept = KEPT.iter().find(|(name, _)| name == index);
        let path = kept.map_or_else(
            || format!("/{}/_search", encode(index)),
            |(_, api)| format!("/_plugins/_ml/{api}/_search"),
        );
        self.ask(Method::POST, &path, Some(body)).await
    }

    async fn search(&self, read: &Params) -> Result<Output, Fault> {
        let wanted = search::written(read)?;
        let found = self.found(&wanted).await.map_err(|fault| {
            if fault.kind == "parsing_exception" {
                return search::invalid(&fault.reason).into();
            }
            fault
        })?;
        if edgewit_agents::is_on(read, "return_raw_response") {
            let part = serde_json::json!({"name": "SearchIndexTool", "dataAsMap": found});
            return Ok(Output::Parts(vec![part]));
        }
        Ok(Output::Text(texts::hits(&found)))
    }

    /// The hits of a search for texts that mean what the tool is given.
    async fn meaning(&self, means: Means, made: &Params, read: &Params) -> Result<String, Fault> {
        let found = self.found(&search::meaning(means, made, read)?).await?;
        let hits = texts::hits(&found);
        Ok(if hits.is_empty() {
            texts::NO_MATCH.to_owned()
        } else {
            hits
        })
    }

    /// What a model answers from the documents that mean what the tool is given.
    async fn answer(&self, made: &Params, read: &Params) -> Result<Output, Fault> {
        let (means, found_with) = search::for_answer(made)?;
        if !search::is_answered(made) {
            return Ok(Output::Text(self.meaning(means, &found_with, read).await?));
        }
        let model = id(made, "inference_model_id", "Model ID")?;
        let found = self
            .found(&search::meaning(means, &found_with, read)?)
            .await?;
        let context = texts::context(&found);
        let context = if context.is_empty() {
            context
        } else {
            Value::from(context).to_string()
        };
        let mut params = read.clone();
        params.insert("output_field".to_owned(), context);
        let mut answer = self.model(model, &params).await?;
        Ok(match answer.remove("response") {
            Some(Value::String(text)) => Output::Text(text),
            other => Output::Value(other.unwrap_or_default()),
        })
    }

    /// What the server behind a connector answers.
    async fn connector(&self, made: &Params, read: Params) -> Result<Output, Fault> {
        let id = id(made, "connector_id", "Connector ID")?;
        allowed(self.caller.as_deref(), CONNECTOR).map_err(OpenSearchError::from)?;
        let connector = self.registry.connector(id).map_err(|_| {
            // It does not say this as the API of the connectors does.
            Refusal::status(404, format!("Failed to find connector:{id}"))
        })?;
        let connector = connector.for_tool()?;
        let input = Input::Parameters(read);
        let ml = &self.node.ml;
        let outputs = ml
            .call(&self.node.settings, &connector, &input, &|| Ok(()))
            .await?;
        let mut answer = tensor::answer(&outputs);
        let parts = match answer.pointer_mut("/inference_results/0/output") {
            Some(Value::Array(parts)) => mem::take(parts),
            _ => Vec::new(),
        };
        Ok(Output::Parts(parts))
    }
}
