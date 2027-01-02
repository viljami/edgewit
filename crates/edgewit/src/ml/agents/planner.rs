//! The tool that lets a model write a query (`QueryPlanningTool`, ADR 0506).

use axum::http::Method;
use edgewit_agents::{
    Params,
    fault::Fault,
    output::Output,
    planner::{Planner, Question, is_nothing},
};
use edgewit_ml::Refusal;
use serde_json::{Map, Value, json};

use super::{
    run::{Run, time},
    tools::id,
};
use crate::sm_jobs::encode;

/// The parameter with the model of the agent, which the tool asks when it has none of its own.
pub(super) const OF_AGENT: &str = "agent_llm_model_id";

impl Run {
    /// The query that a model writes for the question in `read`.
    pub(super) async fn planned(&self, made: &Params, read: &Params) -> Result<Output, Fault> {
        let mut made = made.clone();
        if let Some(model) = made.get(OF_AGENT).cloned() {
            made.entry("model_id".to_owned()).or_insert(model);
        }
        let planner = Planner::new(&made)?;
        let question = Question::new(read)?;
        id(&made, "model_id", "Model ID")?;
        let template = match planner.choice(&question) {
            Some(choice) => self.chosen(&made, &choice).await?,
            None => None,
        };
        let mappings = self.mappings_of(&question.index).await?;
        let sample = self.sample(&question.index).await?;
        let now = format!("Current date and time: {}", time(None));
        let known = (&mappings, sample.as_ref());
        let asked = planner.asked(question, template.as_deref(), known, &now);
        let answer = self.told(&made, &asked).await?.text();
        Ok(Output::Text(planner.query(&answer, &asked)?))
    }

    /// The text of the stored template that a model chooses, when it is given `choice`.
    async fn chosen(&self, made: &Params, choice: &Params) -> Result<Option<String>, Fault> {
        let name = self.told(made, choice).await?.text();
        if is_nothing(&name) {
            return Ok(None);
        }
        let path = format!("/_scripts/{}", encode(&name));
        let found = match self.ask(Method::GET, &path, None).await {
            Ok(found) => found,
            // The query is planned without a template that is not there.
            Err(fault) if fault.status == 404 => return Ok(None),
            Err(fault) => return Err(fault),
        };
        let source = found["script"]["source"].as_str();
        Ok(source.map(str::to_owned))
    }

    /// The mappings of the first index that `name` stands for.
    async fn mappings_of(&self, name: &str) -> Result<Value, Fault> {
        let path = format!("/{}/_mapping", encode(name));
        let found = self.ask(Method::GET, &path, None).await;
        let found = found.map_err(|fault| match fault.kind.as_str() {
            "index_not_found_exception" => {
                Refusal::bad("Index does not exist or is not available").into()
            }
            _ => fault,
        })?;
        let first = found.as_object().and_then(|all| all.values().next());
        let Some(first) = first else {
            let why = format!("Failed to extract index mapping: no mappings found for {name}");
            return Err(Refusal::bad(why).into());
        };
        Ok(json!({"_doc": first["mappings"]}))
    }

    /// A document of the index `name`, if there is one.
    async fn sample(&self, name: &str) -> Result<Option<Map<String, Value>>, Fault> {
        let body = json!({"size": 1, "track_total_hits": false, "sort": ["_doc"]});
        let path = format!("/{}/_search", encode(name));
        let mut found = self.ask(Method::POST, &path, Some(&body)).await?;
        let sample = found.pointer_mut("/hits/hits/0/_source").map(Value::take);
        Ok(sample.and_then(|sample| match sample {
            Value::Object(sample) => Some(sample),
            _ => None,
        }))
    }
}
