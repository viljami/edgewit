//! `graphlookup` (ADR 0417): the documents of an index that lead on from a value, step by step.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{Map, Value};

use super::{Table, column};
use crate::{
    breaker,
    mapping::{FieldType, Properties},
    ppl::command::{Graph, Start},
    sql::{
        SqlError,
        expression::Dialect,
        kind::Kind,
        memory::{self, Kept},
    },
};

const WHAT: &str = "graphlookup";

/// A document as it is shown, and the values that the next step looks for.
struct Node {
    shown: Map<String, Value>,
    next: Vec<String>,
    /// The first document that is just like it.
    like: usize,
}

/// The documents, and where those with a value are.
struct Net {
    nodes: Vec<Node>,
    at: HashMap<String, Vec<usize>>,
}

/// Each value of `value`, as a search for it is written.
fn terms(value: Option<&Value>) -> Vec<String> {
    let values = match value {
        Some(Value::Array(values)) => values.as_slice(),
        Some(value) => std::slice::from_ref(value),
        None => &[],
    };
    let terms = values.iter().filter_map(|value| match value {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(
            // `1.0` is found by `1`.
            number
                .as_f64()
                .filter(|_| number.is_f64())
                .map_or_else(|| number.to_string(), |number| number.to_string()),
        ),
        value => Some(value.to_string()),
    });
    terms.collect()
}

impl Net {
    fn new(table: &Table, graph: &Graph) -> Result<Self, SqlError> {
        table.field(&graph.from)?;
        table.field(&graph.to)?;
        let mut at: HashMap<String, Vec<usize>> = HashMap::new();
        let mut first: HashMap<String, usize> = HashMap::new();
        let mut nodes = Vec::with_capacity(table.rows.len());
        for (place, row) in table.rows.iter().enumerate() {
            let (from, to) = (terms(row.get(&graph.from)), terms(row.get(&graph.to)));
            let mut found: BTreeSet<&String> = to.iter().collect();
            if graph.is_both {
                found.extend(&from);
            }
            for value in found {
                at.entry(value.clone()).or_default().push(place);
            }
            let shown = table.shown(row);
            let text = serde_json::to_string(&shown).unwrap_or_default();
            let mut next = from;
            if graph.is_both {
                next.extend(to);
            }
            nodes.push(Node {
                shown,
                next,
                like: *first.entry(text).or_insert(place),
            });
        }
        Ok(Self { nodes, at })
    }

    /// The documents that `start` leads to, each once and with its step's number under the name `depth`.
    fn reached(&self, start: &[String], graph: &Graph) -> Vec<Value> {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut shown: HashSet<usize> = HashSet::new();
        let mut reached = Vec::new();
        let mut step = 0;
        let mut values: Vec<&str> = Vec::new();
        for value in start {
            if let Some((value, _)) = self.at.get_key_value(value) {
                values.push(value);
            }
        }
        seen.extend(&values);
        while !values.is_empty() {
            let places: BTreeSet<usize> = values
                .iter()
                .filter_map(|value| self.at.get(*value))
                .flatten()
                .copied()
                .collect();
            values = Vec::new();
            for place in places {
                let node = &self.nodes[place];
                if shown.insert(node.like) {
                    let mut row = node.shown.clone();
                    if let Some(depth) = &graph.depth {
                        row.insert(depth.clone(), step.into());
                    }
                    reached.push(row.into());
                }
                let next = node.next.iter().map(String::as_str);
                values.extend(next.filter(|value| seen.insert(value)));
            }
            step += 1;
            if step > graph.steps {
                break;
            }
        }
        reached
    }
}

impl Table {
    /// The values of `row` that are shown.
    fn shown(&self, row: &Map<String, Value>) -> Map<String, Value> {
        let shown = self.columns.iter().filter_map(|column| {
            let value = row.get(&column.name).filter(|value| !value.is_null())?;
            Some((column.name.clone(), value.clone()))
        });
        shown.collect()
    }

    /// The rows with the documents of `found` that they lead to.
    pub(super) fn reaching(mut self, graph: &Graph, found: &[Self]) -> Result<Self, SqlError> {
        let Some(other) = found.first() else {
            return Ok(self);
        };
        let net = Net::new(other, graph)?;
        let mut kept = Kept::default();
        kept.grew(other.size(), WHAT, Dialect::Ppl)?;
        // As in OpenSearch, a field that the rows do not have leads nowhere.
        let start = |row: &Map<String, Value>, field: &str| -> Vec<String> {
            terms(row.get(field).filter(|_| self.has(field)))
        };
        let list = || Kind::list(FieldType::Object(Properties::default()));
        let at_once = match &graph.start {
            Start::Values(values) => {
                let first = values.iter().flat_map(|value| terms(Some(value)));
                Some((first.collect::<Vec<_>>(), None))
            }
            Start::Field(field) if graph.is_batch => {
                let rows = self.rows.iter();
                let first = rows.clone().flat_map(|row| start(row, field));
                let shown = rows.map(|row| Value::from(self.shown(row))).collect();
                Some((first.collect(), Some((field.clone(), shown))))
            }
            Start::Field(_) => None,
        };
        if let Some((first, rows)) = at_once {
            let mut columns = Vec::new();
            let mut values = Vec::new();
            if let Some((name, rows)) = rows {
                columns.push(column(name, list()));
                values.push(Value::Array(rows));
            }
            columns.push(column(graph.name.clone(), list()));
            values.push(net.reached(&first, graph).into());
            return Ok(Self::of_groups(columns, vec![values]));
        }
        let Start::Field(field) = &graph.start else {
            return Ok(self);
        };
        let mut lists = Vec::with_capacity(self.rows.len());
        for row in &self.rows {
            memory::check(Dialect::Ppl)?;
            let reached = Value::from(net.reached(&start(row, field), graph));
            kept.grew(breaker::size_of(&reached), WHAT, Dialect::Ppl)?;
            lists.push(reached);
        }
        self.add(&graph.name, list(), lists);
        Ok(self)
    }
}

#[cfg(test)]
mod tests;
