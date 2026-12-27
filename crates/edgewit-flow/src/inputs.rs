//! What a step gets: outputs of the nodes before it, parameters, and what the template says.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::{
    Refusal,
    steps::Step,
    workflow::{JSON, Node, Texts},
};

type Fields = Map<String, Value>;

/// Outputs by the id of the node that has them.
pub type Outputs = BTreeMap<String, Fields>;

/// Where the inputs of a node come from.
#[derive(Debug, Clone, Copy)]
pub struct Sources<'a> {
    /// The id of the workflow.
    pub workflow: &'a str,
    pub node: &'a Node,
    /// The nodes right before it.
    pub before: &'a Outputs,
    /// The `user_params` of the workflow.
    pub shared: &'a Texts,
    /// What the request says that carries the workflow out.
    pub params: &'a Texts,
}

/// `text` as it stands inside a text of JSON.
fn escaped(text: &str) -> String {
    let quoted = Value::from(text).to_string();
    quoted[1..quoted.len() - 1].to_owned()
}

impl Sources<'_> {
    /// What stands for `name` in `${{ name }}`: a parameter, or `node.output`.
    fn named(&self, name: &str) -> Option<&str> {
        if let Some(text) = self.params.get(name) {
            return Some(text);
        }
        let (node, output) = name.split_once('.')?;
        self.before.get(node)?.get(output)?.as_str()
    }

    /// `text` with what its `${{ }}` stand for; those that stand for nothing stay.
    fn filled(&self, text: &str, is_json: bool) -> String {
        let mut filled = String::new();
        let mut rest = text;
        while let Some((start, after)) = rest.split_once("${{") {
            let Some((name, end)) = after.split_once("}}") else {
                break;
            };
            filled += start;
            match self.named(name.trim()) {
                Some(value) if is_json => filled += &escaped(value),
                Some(value) => filled += value,
                None => {
                    // The next one may begin inside of it.
                    filled += "${{";
                    rest = after;
                    continue;
                }
            }
            rest = end;
        }
        filled + rest
    }

    fn fill(&self, value: &mut Value, is_json: bool) {
        match value {
            Value::String(text) => *text = self.filled(text, is_json),
            Value::Array(list) => list.iter_mut().for_each(|value| self.fill(value, is_json)),
            Value::Object(fields) => {
                fields
                    .values_mut()
                    .for_each(|value| self.fill(value, is_json));
            }
            _ => {}
        }
    }

    /// The output `name` that the node takes from another one.
    pub(crate) fn taken(&self, name: &str) -> Option<Value> {
        let mut taken = self.node.previous_node_inputs.iter();
        let (node, _) = taken.find(|(_, output)| *output == name)?;
        self.before.get(node)?.get(name).cloned()
    }

    /// The input `name`, before anything is filled in.
    fn input(&self, name: &str) -> Option<Value> {
        let shared = || self.shared.get(name).map(|text| text.clone().into());
        let own = || self.node.user_inputs.get(name).cloned();
        let any = || {
            let mut nodes = self.before.values();
            nodes.find_map(|outputs| outputs.get(name).cloned())
        };
        let taken = self.taken(name);
        taken.or_else(shared).or_else(own).or_else(any)
    }

    /// What `step` gets.
    ///
    /// # Errors
    ///
    /// Something is missing that it cannot do without.
    pub fn gather(&self, step: &Step) -> Result<Fields, Refusal> {
        let mut inputs = Fields::new();
        for name in step.inputs.iter().chain(step.also) {
            // Tools come from several nodes.
            if *name == "tools" {
                inputs.insert((*name).to_owned(), self.tools().into());
                continue;
            }
            if let Some(mut value) = self.input(name) {
                self.fill(&mut value, JSON.contains(name));
                inputs.insert((*name).to_owned(), value);
            }
        }
        let missing: Vec<&str> = step
            .inputs
            .iter()
            .copied()
            .filter(|name| !inputs.contains_key(*name))
            .collect();
        if missing.is_empty() {
            return Ok(inputs);
        }
        Err(Refusal::bad(format!(
            "Missing required inputs [{}] in workflow [{}] node [{}]",
            missing.join(", "),
            self.workflow,
            self.node.id
        )))
    }

    /// The tools of an agent: first those in `tools_order`, then the others that it takes.
    fn tools(&self) -> Vec<Value> {
        let ordered = self.node.user_inputs.get("tools_order");
        let ordered = ordered.and_then(Value::as_array).into_iter().flatten();
        let mut nodes: Vec<&str> = ordered.filter_map(Value::as_str).collect();
        for (node, output) in &self.node.previous_node_inputs {
            if output == "tools" && !nodes.contains(&node.as_str()) {
                nodes.push(node);
            }
        }
        let nodes = nodes.into_iter();
        nodes
            .filter_map(|node| self.before.get(node)?.get("tools").cloned())
            .collect()
    }
}

#[cfg(test)]
mod tests;
