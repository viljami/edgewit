//! What is done again when the template of a workflow changes that was carried out.

use crate::{
    Refusal, act, check::Planned, inputs::Outputs, state::Resource, steps, workflow::Workflow,
};

/// What a changed template needs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Again {
    /// The steps, in their order.
    pub planned: Vec<Planned>,
    /// The outputs of the nodes that stay as they are.
    pub kept: Outputs,
}

/// What has to be done for `planned`, the new workflow in its order, after `old` was carried out and made `resources`.
/// Tools are made again: they are only told to the agents that come after them.
///
/// # Errors
///
/// A node is gone, one changed that cannot, or nothing changed at all.
pub fn again(
    planned: Vec<Planned>,
    old: &Workflow,
    resources: &[Resource],
) -> Result<Again, Refusal> {
    let is_there = |id: &str| planned.iter().any(|new| new.node.id == id);
    if !old.nodes.iter().all(|node| is_there(&node.id)) {
        return Err(Refusal::bad(
            "Workflow Step deletion is not supported when reprovisioning a template.",
        ));
    }
    let mut again = Again::default();
    let mut has_changed = false;
    for mut one in planned {
        let before = old.nodes.iter().find(|node| node.id == one.node.id);
        if before.is_some_and(|before| *before == one.node) {
            if one.step.name == "create_tool" {
                again.planned.push(one);
                continue;
            }
            let made = resources
                .iter()
                .find(|made| made.workflow_step_id == one.node.id);
            if let Some(made) = made {
                again.kept.insert(one.node.id, act::kept(made));
            }
            continue;
        }
        has_changed = true;
        if before.is_some() && one.step.name != "create_tool" {
            let update = one.step.update.ok_or_else(|| {
                let id = &one.node.id;
                Refusal::bad(format!(
                    "Workflow Step {id} does not support updates when reprovisioning."
                ))
            })?;
            one.step = steps::find(update)?;
        }
        again.planned.push(one);
    }
    if !has_changed {
        return Err(Refusal::bad("Template does not contain any modifications"));
    }
    Ok(again)
}

#[cfg(test)]
mod tests;
