//! The tools of the MCP server (ADR 0352). Several are kept, changed or removed at once, or none.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::{At, Registry, check_room};
use crate::{
    Refusal,
    fields::{list, object, written},
    served::Served,
};

/// Whether there is a kind of tool with this name.
pub type IsKnown<'a> = &'a dyn Fn(&str) -> bool;

/// OpenSearch's errors for tools that are not there.
fn failed(reason: impl Into<String>) -> Refusal {
    Refusal {
        kind: "exception",
        ..Refusal::status(500, reason)
    }
}

fn invalid(reason: &str) -> Refusal {
    Refusal {
        kind: "action_request_validation_exception",
        ..Refusal::bad(format!("Validation Failed: 1: {reason};"))
    }
}

/// The tools in `body`, of which there is at least one.
fn given(body: &Value) -> Result<&[Value], Refusal> {
    let tools = list(object(body, "request")?, "tools")?;
    let tools = tools.filter(|tools| !tools.is_empty());
    tools.ok_or_else(|| invalid("tools list can not be null"))
}

fn check_twice<'a>(names: impl Iterator<Item = &'a str>) -> Result<(), Refusal> {
    let mut seen = HashSet::new();
    for name in names {
        if !seen.insert(name) {
            let reason = format!("duplicate tool name: {name} found in the request");
            return Err(invalid(&reason));
        }
    }
    Ok(())
}

impl Registry {
    /// Serves the tools in `body`.
    ///
    /// # Errors
    ///
    /// One of them cannot be used, or its name is taken.
    pub fn serve(&mut self, body: &Value, is_known: IsKnown, at: At) -> Result<Value, Refusal> {
        let tools = given(body)?.iter().map(|tool| Served::read(tool, at.now));
        let tools: Vec<Served> = tools.collect::<Result<_, _>>()?;
        if tools.iter().any(|tool| tool.name.trim().is_empty()) {
            return Err(invalid("tool name can not be null or blank"));
        }
        if !tools.iter().all(|tool| is_known(&tool.kind)) {
            return Err(invalid("Unrecognized tool in request"));
        }
        check_twice(tools.iter().map(|tool| tool.name.as_str()))?;
        if tools
            .iter()
            .any(|tool| self.served.get(&tool.name).is_some())
        {
            let reason = "Unable to register tool: a tool with the same name already exists.";
            return Err(Refusal::bad(reason));
        }
        for tool in tools {
            check_room(&self.served, "tools")?;
            self.served.put(&tool.name.clone(), tool);
        }
        Ok(json!({at.node: {"created": true}}))
    }

    /// Changes the tools in `body`.
    ///
    /// # Errors
    ///
    /// One of them is not there, or a change cannot be used.
    pub fn update_served(&mut self, body: &Value, at: At) -> Result<Value, Refusal> {
        let changes = given(body)?;
        let names = changes.iter().map(Served::named);
        let names: Vec<String> = names.collect::<Result<_, _>>()?;
        check_twice(names.iter().map(String::as_str))?;
        let gone: Vec<&str> = self.gone(&names);
        if gone.len() == names.len() {
            let reason = "Failed to update tools as none of them is found in index";
            return Err(failed(reason));
        }
        if !gone.is_empty() {
            let reason = "Failed to find one or more requested tools in system index";
            return Err(failed(reason));
        }
        for (name, change) in names.iter().zip(changes) {
            if let Some(mut tool) = self.served.get(name).cloned() {
                tool.update(change, at.now)?;
                self.served.put(name, tool);
            }
        }
        Ok(json!({at.node: {"updated": true}}))
    }

    /// Serves the tools whose names are in the list `body` no longer.
    ///
    /// # Errors
    ///
    /// One of them is not there.
    pub fn remove_served(&mut self, body: &Value, at: At) -> Result<Value, Refusal> {
        let names = body.as_array();
        let names = names.ok_or_else(|| Refusal::bad("the names of the tools must be a list"))?;
        let names: Vec<String> = names.iter().map(written).collect();
        if names.is_empty() {
            return Err(invalid("tools list can not be null"));
        }
        let gone = self.gone(&names);
        if gone.len() == names.len() {
            let reason = "Unable to remove tools as no tool in the request found in system index";
            return Err(failed(reason));
        }
        if !gone.is_empty() {
            return Err(failed(format!(
                "Unable to remove tools as these tools: [{}] are not found in system index",
                gone.join(", ")
            )));
        }
        for name in &names {
            self.served.entries.remove(name);
        }
        Ok(json!({at.node: {"removed": true}}))
    }

    /// Those of `names` that no tool has.
    fn gone<'a>(&self, names: &'a [String]) -> Vec<&'a str> {
        let gone = names.iter().filter(|name| self.served.get(name).is_none());
        gone.map(String::as_str).collect()
    }
}

#[cfg(test)]
mod tests;
