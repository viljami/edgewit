//! Agents that write the query of a search (ADR 0506).

use std::sync::Arc;

use edgewit_agents::{fault::Fault, searching};
use edgewit_core::{
    error::{ErrorKind, IndexError, Thrown},
    ingest::models::Request,
    search_pipeline::{
        asked::Written,
        request::agentic::{Phase, failed},
    },
};
use edgewit_ml::{agent::Agent, registry::Registry};
use edgewit_security::Subject;
use serde_json::Value;

use super::{check_on, run::Run};
use crate::{error::OpenSearchError, node::Node};

/// What a caller needs to have an agent asked.
pub(crate) const EXECUTE: &str = "cluster:admin/opensearch/ml/execute";

/// The queries that the agent writes for the questions of `request`, asked by `caller`.
///
/// # Errors
///
/// There is no such agent, it fails, or it writes none.
pub(crate) async fn queries(
    node: &Node,
    registry: &Registry,
    request: &Request,
    caller: Option<&Subject>,
) -> Result<Vec<Value>, IndexError> {
    check_on(node).map_err(OpenSearchError::from)?;
    let run = Run::of(
        Arc::new(node.clone()),
        Arc::new(registry.clone()),
        caller.cloned().map(Arc::new),
    );
    let run = run.map_err(told)?;
    let mut queries = Vec::new();
    for text in &request.texts {
        let question = serde_json::from_str(text).unwrap_or_default();
        let query = Box::pin(run.query(&request.model, &question)).await;
        queries.push(query?.to_value());
    }
    Ok(queries)
}

/// The error that `fault` is.
fn told(fault: Fault) -> IndexError {
    let kind = ErrorKind::Thrown(Thrown::of(&fault.kind));
    IndexError::of(kind, fault.reason)
}

impl Run {
    async fn query(&self, id: &str, question: &Value) -> Result<Written, IndexError> {
        let at = |phase: Phase| move |fault: Fault| failed(id, phase, told(fault));
        let agent = self.registry.agent(id).cloned();
        let agent = agent.map_err(|why| at(Phase::Info)(why.into()))?;
        searching::fits(&agent, question).map_err(|why| at(Phase::Info)(why.into()))?;
        let written = Box::pin(self.write(id, &agent, question)).await;
        written.map_err(at(Phase::Run))
    }

    async fn write(&self, id: &str, agent: &Agent, question: &Value) -> Result<Written, Fault> {
        let params = searching::asked(agent, question)?;
        let parts = self.within(id.to_owned(), params, 0).await?;
        let written = searching::written(agent, &parts)?;
        Ok(Written {
            query: written.query,
            steps: written.steps,
            memory: written.memory,
            index: written.index,
        })
    }
}
