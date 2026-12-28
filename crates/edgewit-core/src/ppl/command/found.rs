//! What `patterns` and `graphlookup` ask for (ADR 0417).

use serde_json::Value;

use crate::{ppl::parser::Query, sql::expression::Expr};

/// `patterns message by host method=brain mode=aggregation`: the lines of a field by what they have in common.
#[derive(Debug, Clone, PartialEq)]
pub struct Patterns {
    pub field: Expr,
    pub by: Vec<String>,
    /// What the column of the patterns is called.
    pub name: String,
    /// Whether the lines are compared with one another, instead of `pattern` being taken out of each.
    pub is_brain: bool,
    /// The regular expression that `<*>` stands for.
    pub pattern: Option<String>,
    /// Whether there is a row for each pattern, instead of a pattern for each row.
    pub is_grouped: bool,
    /// Whether places that vary are numbered, and their values shown.
    pub is_numbered: bool,
    pub samples: usize,
    /// How many lines are compared at a time.
    pub at_once: usize,
    pub words: usize,
    pub share: f32,
}

/// `graphlookup staff start=boss edge=boss-->name maxDepth=2 as chain`: the documents that lead on from a value, step by step.
#[derive(Debug, Clone, PartialEq)]
pub struct Graph {
    /// The documents, those that `filter` keeps.
    pub search: Query,
    pub start: Start,
    /// The field with the values of the next step, and the one that they are looked for in.
    pub from: String,
    pub to: String,
    /// Whether the steps go both ways.
    pub is_both: bool,
    /// How many steps are made after the first.
    pub steps: u64,
    /// Where a document has the number of its step.
    pub depth: Option<String>,
    /// Whether all rows start together, and become one.
    pub is_batch: bool,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Start {
    /// The values of a field of each row.
    Field(String),
    /// These, in a query without rows of its own.
    Values(Vec<Value>),
}
