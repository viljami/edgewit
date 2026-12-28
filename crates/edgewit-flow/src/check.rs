//! Whether a workflow can be carried out, and in which order.

use std::time::Duration;

use crate::{
    Refusal, graph,
    steps::{self, DENIED, Step},
    template::Template,
    time,
    workflow::{Node, Workflow},
};

/// The input of any node that says how long it may take.
const TIMEOUT: &str = "node_timeout";

/// What a node does, and how long it may take.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    pub node: Node,
    pub step: &'static Step,
    pub timeout: Duration,
}

/// How long `node`, which is a `step`, may take.
fn timeout(node: &Node, step: &Step) -> Result<Duration, Refusal> {
    let Some(value) = node.user_inputs.get(TIMEOUT) else {
        return Ok(Duration::from_secs(step.seconds()));
    };
    let name = format!("{}.user_inputs.{TIMEOUT}", node.id);
    time::parse(value.as_str().unwrap_or_default(), &name)
}

/// Refuses a node that lacks an input which no node before it brings.
fn check_inputs(workflow: &Workflow, planned: &[Planned], one: &Planned) -> Result<(), Refusal> {
    let has = |name: &&&str| {
        let mut before = workflow.before(&one.node.id);
        let is_brought = before.any(|id| {
            let mut nodes = planned.iter();
            nodes.any(|other| other.node.id == id && other.step.outputs.contains(*name))
        });
        is_brought || one.node.user_inputs.contains_key(**name)
    };
    let missing = one.step.inputs.iter().filter(|name| !has(name));
    let missing: Vec<&str> = missing.copied().collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(Refusal::bad(format!(
        "Invalid workflow, node [{}] missing the following required inputs : [{}]",
        one.node.id,
        missing.join(", ")
    )))
}

/// The nodes of `workflow` in the order in which they are carried out; `id` is that of the workflow, and `most` how many
/// nodes it may have.
///
/// # Errors
///
/// It cannot be carried out.
pub fn plan(workflow: &Workflow, id: &str, most: usize) -> Result<Vec<Planned>, Refusal> {
    let count = workflow.nodes.len();
    if count > most {
        return Err(Refusal::bad(format!(
            "Workflow {id} has {count} nodes, which exceeds the maximum of {most}. Change the setting \
             [plugins.flow_framework.max_workflow_steps] to increase this."
        )));
    }
    let mut nodes = workflow.nodes.iter();
    if let Some(node) = nodes.find(|node| DENIED.contains(&node.kind.as_str())) {
        let reason = format!(
            "The step type [{}] for node [{}] can not be used in a workflow.",
            node.kind, node.id
        );
        return Err(Refusal::new(403, reason));
    }
    let sorted = graph::sort(workflow)?.into_iter();
    let planned = sorted.map(|node| {
        let step = steps::find(&node.kind)?;
        Ok(Planned {
            node: node.clone(),
            step,
            timeout: timeout(node, step)?,
        })
    });
    let planned: Vec<Planned> = planned.collect::<Result<_, Refusal>>()?;
    for one in &planned {
        check_inputs(workflow, &planned, one)?;
    }
    Ok(planned)
}

/// Checks all workflows of `template`.
///
/// # Errors
///
/// One of them cannot be carried out.
pub fn check(template: &Template, id: &str, most: usize) -> Result<(), Refusal> {
    let mut workflows = template.workflows.values();
    workflows.try_for_each(|workflow| plan(workflow, id, most).map(drop))
}

#[cfg(test)]
mod tests;
