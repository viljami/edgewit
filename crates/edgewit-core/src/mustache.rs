//! Mustache templates as OpenSearch renders them in searches and stored scripts: mustache.java 0.9.14 with OpenSearch's
//! `toJson`, `join` and `url`. Where whitespace goes, what a list prints as and which mistakes pass is that library's.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search-template/>

mod lookup;
mod parse;
mod reader;
mod render;

use serde_json::Value;

use crate::error::{ErrorKind, IndexError};

/// How `{{name}}` writes a value. `{{{name}}}` and `{{&name}}` write it as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Escape {
    /// As the inside of a JSON string.
    #[default]
    Json,
    /// As it is.
    Plain,
    /// As in a form that a browser sends.
    Url,
}

/// How much a template may write. Sections in each other over one list multiply, so a short template can go on for days.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// How many parts, texts and tags alike, each repetition counted.
    pub parts: u32,
    pub bytes: usize,
}

impl Limits {
    /// Those of a search.
    pub const SEARCH: Self = Self {
        parts: 10_000_000,
        bytes: 64 * 1024 * 1024,
    };
}

/// A part of a template.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    Text(String),
    /// A tag that writes nothing, such as a comment.
    Nothing,
    Value {
        name: String,
        escape: bool,
        line: u32,
    },
    /// `{{#name}}` and, `inverted`, `{{^name}}`.
    Section {
        name: String,
        inverted: bool,
        line: u32,
        nodes: Vec<Self>,
    },
    /// `{{$name}}` and `{{?name}}`: what is inside.
    Block(Vec<Self>),
    /// `{{#toJson}}name{{/toJson}}`: the value as JSON.
    Json {
        name: Option<String>,
        line: u32,
    },
    /// `{{#join}}name{{/join}}`: the entries of a list with `delimiter` between them; what is inside for all else.
    Join {
        name: Option<String>,
        delimiter: String,
        line: u32,
        nodes: Vec<Self>,
    },
    /// `{{#url}}…{{/url}}`: what is inside, encoded as in a form.
    Url(Vec<Self>),
}

/// A parsed template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    nodes: Vec<Node>,
    escape: Escape,
}

impl Template {
    /// Parses `source`.
    ///
    /// # Errors
    ///
    /// `script_exception`, with the parser's error as its cause: a tag or section that is not closed, a partial, or a
    /// `toJson` or `join` without one name.
    pub fn parse(source: &str, escape: Escape) -> Result<Self, IndexError> {
        let nodes = parse::parse(source).map_err(|reason| refused(source, reason))?;
        Ok(Self { nodes, escape })
    }

    /// The template with the values of `model`.
    ///
    /// # Errors
    ///
    /// `mustache_exception` for a position a list does not have; `illegal_argument_exception` for a template that writes
    /// more than `limits` say.
    pub fn render(&self, model: &Value, limits: Limits) -> Result<String, IndexError> {
        render::render(&self.nodes, self.escape, model, limits)
    }
}

fn refused(source: &str, reason: String) -> IndexError {
    IndexError::of(ErrorKind::ScriptException, reason.clone())
        .with_metadata("script_stack", "")
        .with_metadata("script", source)
        .with_metadata("lang", "mustache")
        .with_caused_by(IndexError::of(ErrorKind::MustacheException, reason))
}

/// `reason` with the place the library adds to it.
fn at_line(reason: &str, line: u32) -> String {
    format!("{reason} @[query-template:{line}]")
}

#[cfg(test)]
mod tests;
