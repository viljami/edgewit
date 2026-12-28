//! What a workflow is made of: nodes, each of which is a step, and the edges between them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::Refusal;

type Fields = Map<String, Value>;

/// The inputs that are JSON of their own, and are kept as a text.
pub(crate) const JSON: [&str; 5] = [
    "configurations",
    "interface",
    "llm",
    "context_management",
    "model",
];

/// What nobody is shown.
const SECRET: &str = "credential";

/// Texts by their names.
pub type Texts = BTreeMap<String, String>;

/// One step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    /// Which output is taken from which node.
    pub previous_node_inputs: Texts,
    pub user_inputs: Fields,
}

/// That the node `dest` comes after `source`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Edge {
    pub source: String,
    pub dest: String,
}

/// The steps and their order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workflow {
    pub user_params: Texts,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

/// The fields of `value`, which has to be an object.
pub(crate) fn fields(value: &Value) -> Result<&Fields, Refusal> {
    value.as_object().ok_or_else(Refusal::content)
}

/// The entries of `value`, which has to be a list.
pub(crate) fn entries(value: &Value) -> Result<&[Value], Refusal> {
    let entries = value.as_array().ok_or_else(Refusal::content)?;
    Ok(entries)
}

/// What `value` is as a text; numbers and booleans are written as one.
pub(crate) fn text(value: &Value) -> Result<String, Refusal> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Number(_) | Value::Bool(_) => Ok(value.to_string()),
        _ => Err(Refusal::content()),
    }
}

fn texts(value: &Value) -> Result<Texts, Refusal> {
    let texts = fields(value)?.iter();
    texts
        .map(|(name, value)| Ok((name.clone(), text(value)?)))
        .collect()
}

/// An entry of a list, such as an action of a connector: its lists become texts, as in OpenSearch.
fn entry(value: &Value) -> Result<Value, Refusal> {
    let mut entry = Fields::new();
    for (name, value) in fields(value)? {
        let kept = match value {
            Value::Object(_) => json!(texts(value)?),
            Value::Array(list) => {
                let list = list.iter().map(|value| match value {
                    Value::Number(number) => Ok(number.to_string()),
                    _ => Ok(format!("\"{}\"", text(value)?)),
                });
                let list: Vec<String> = list.collect::<Result<_, Refusal>>()?;
                format!("[{}]", list.join(", ")).into()
            }
            _ => text(value)?.into(),
        };
        entry.insert(name.clone(), kept);
    }
    Ok(entry.into())
}

/// The input `name` of a node.
fn input(name: &str, value: &Value) -> Result<Value, Refusal> {
    Ok(match value {
        Value::Null => {
            let reason = format!("Unable to parse field [{name}] in a node object.");
            return Err(Refusal::bad(reason));
        }
        Value::Object(_) if JSON.contains(&name) => value.to_string().into(),
        Value::Object(_) if name != "guardrails" => json!(texts(value)?),
        Value::Array(list) if name == "tools_order" => {
            let nodes: Vec<String> = list.iter().map(text).collect::<Result<_, _>>()?;
            json!(nodes)
        }
        Value::Array(list) if name != "processors" => {
            let list: Vec<Value> = list.iter().map(entry).collect::<Result<_, _>>()?;
            list.into()
        }
        _ => value.clone(),
    })
}

impl Node {
    fn parse(value: &Value) -> Result<Self, Refusal> {
        let (mut id, mut kind) = (None, None);
        let (mut previous_node_inputs, mut user_inputs) = (Texts::new(), Fields::new());
        for (name, value) in fields(value)? {
            match name.as_str() {
                "id" => id = Some(text(value)?),
                "type" => kind = Some(text(value)?),
                "previous_node_inputs" => previous_node_inputs = texts(value)?,
                "user_inputs" => {
                    for (name, value) in fields(value)? {
                        user_inputs.insert(name.clone(), input(name, value)?);
                    }
                }
                _ => {
                    let reason = format!("Unable to parse field [{name}] in a node object.");
                    return Err(Refusal::bad(reason));
                }
            }
        }
        let (Some(id), Some(kind)) = (id, kind) else {
            return Err(Refusal::bad(
                "An node object requires both an id and type field.",
            ));
        };
        Ok(Self {
            id,
            kind,
            previous_node_inputs,
            user_inputs,
        })
    }

    /// The node as the API shows it: without credentials.
    fn show(&self) -> Value {
        let mut inputs = self.user_inputs.clone();
        inputs.remove(SECRET);
        for name in JSON {
            let Some(Value::String(kept)) = inputs.get_mut(name) else {
                continue;
            };
            if let Ok(Value::Object(mut fields)) = serde_json::from_str(kept)
                && fields.remove(SECRET).is_some()
            {
                *kept = Value::from(fields).to_string();
            }
        }
        json!({
            "id": self.id,
            "type": self.kind,
            "previous_node_inputs": self.previous_node_inputs,
            "user_inputs": inputs,
        })
    }
}

impl Edge {
    fn parse(value: &Value) -> Result<Self, Refusal> {
        let (mut source, mut dest) = (None, None);
        for (name, value) in fields(value)? {
            match name.as_str() {
                "source" => source = Some(text(value)?),
                "dest" => dest = Some(text(value)?),
                _ => {
                    let reason = format!("Unable to parse field [{name}] in an edge object.");
                    return Err(Refusal::bad(reason));
                }
            }
        }
        source
            .zip(dest)
            .map(|(source, dest)| Self { source, dest })
            .ok_or_else(|| Refusal::bad("An edge object requires both a source and dest field."))
    }
}

impl Workflow {
    /// What `value` says. A node that takes something from another one comes after it, also without an edge.
    ///
    /// # Errors
    ///
    /// It has no node, or something in it cannot be read.
    pub fn parse(value: &Value) -> Result<Self, Refusal> {
        let (mut user_params, mut nodes, mut edges) = (Texts::new(), Vec::new(), Vec::new());
        for (name, value) in fields(value)? {
            match name.as_str() {
                "user_params" => user_params = texts(value)?,
                "nodes" => nodes = parse_all(value, Node::parse)?,
                "edges" => edges = parse_all(value, Edge::parse)?,
                _ => {}
            }
        }
        if nodes.is_empty() {
            return Err(Refusal::bad("A workflow must have at least one node."));
        }
        for node in &nodes {
            for source in node.previous_node_inputs.keys() {
                let edge = Edge {
                    source: source.clone(),
                    dest: node.id.clone(),
                };
                if !edges.contains(&edge) {
                    edges.push(edge);
                }
            }
        }
        Ok(Self {
            user_params,
            nodes,
            edges,
        })
    }

    /// The workflow as the API shows it.
    #[must_use]
    pub fn show(&self) -> Value {
        let nodes: Vec<Value> = self.nodes.iter().map(Node::show).collect();
        json!({"user_params": self.user_params, "nodes": nodes, "edges": self.edges})
    }

    /// The ids of the nodes that come right before the node `id`.
    pub fn before<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a str> {
        let edges = self.edges.iter().filter(move |edge| edge.dest == id);
        edges.map(|edge| edge.source.as_str())
    }
}

fn parse_all<T>(
    value: &Value,
    parse: impl Fn(&Value) -> Result<T, Refusal>,
) -> Result<Vec<T>, Refusal> {
    entries(value)?.iter().map(parse).collect()
}

#[cfg(test)]
mod tests;
