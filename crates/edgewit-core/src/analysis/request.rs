//! The body of `_analyze`, parsed and validated as OpenSearch's `AnalyzeAction.Request` is.
//! <https://docs.opensearch.org/3.10/api-reference/analyze-apis/>

use std::fmt::Write as _;

use serde_json::{Map, Value};

use crate::{
    analysis::run::MAX_TOKENS,
    error::{ErrorKind, IndexError},
    json_tree::{self, Kind, Node},
    suggest,
};

const PARSER: &str = "analyze_request";

/// A tokenizer, filter or char filter: by name, or defined in the request (`{"type": ...}`).
#[derive(Debug, Clone, PartialEq)]
pub enum Component {
    Named(String),
    Anonymous(Map<String, Value>),
}

/// A parsed `_analyze` request.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Request {
    pub texts: Vec<String>,
    pub analyzer: Option<String>,
    pub tokenizer: Option<Component>,
    pub filters: Vec<Component>,
    pub char_filters: Vec<Component>,
    pub normalizer: Option<String>,
    pub field: Option<String>,
    pub explain: bool,
    /// The token attributes `explain` shows; all of them when `None`.
    pub attributes: Option<Vec<String>>,
    /// The most tokens that may be made: as many as the index says.
    pub max_tokens: usize,
}

/// Parses an `_analyze` body and validates it for an index (`indexed`) or for none.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for an empty body, `x_content_parse_exception` for a field it does not know or of
/// the wrong type, and `action_request_validation_exception` for a request it refuses.
pub fn parse(body: &[u8], indexed: bool) -> Result<Request, IndexError> {
    let text = String::from_utf8_lossy(body);
    if text.trim().is_empty() {
        return Err(IndexError::parse(
            "request body or source parameter is required",
        ));
    }
    let node = json_tree::parse(&text).map_err(|err| {
        IndexError::of(
            ErrorKind::JsonParseException,
            format!("failed to parse the request body: {err}"),
        )
    })?;
    let Some(fields) = node.fields() else {
        return Err(x_content(
            &node,
            &format!("Expected START_OBJECT but was: {}", node.token()),
        ));
    };
    let mut request = Request {
        max_tokens: MAX_TOKENS,
        ..Request::default()
    };
    for field in fields {
        let value = &field.value;
        match field.name.as_str() {
            "text" => request.texts = strings(value, "text")?,
            "analyzer" => request.analyzer = Some(string(value, "analyzer")?),
            "normalizer" => request.normalizer = Some(string(value, "normalizer")?),
            "field" => request.field = Some(string(value, "field")?),
            "tokenizer" => request.tokenizer = Some(component(value, "tokenizer")?),
            "filter" => request.filters = components(value, "filter")?,
            "char_filter" => request.char_filters = components(value, "char_filter")?,
            "explain" => request.explain = boolean(value)?,
            "attributes" => request.attributes = Some(strings(value, "attributes")?),
            _ => {
                return Err(suggest::unknown_field(PARSER, field));
            }
        }
    }
    validate(&request, indexed)?;
    Ok(request)
}

/// OpenSearch's checks, every failure listed.
fn validate(request: &Request, indexed: bool) -> Result<(), IndexError> {
    let components = request.tokenizer.is_some()
        || !request.filters.is_empty()
        || !request.char_filters.is_empty();
    let mut failures = Vec::new();
    if request.texts.is_empty() {
        failures.push("text is missing");
    }
    if request.normalizer.is_some() && !indexed {
        failures.push("index is required if normalizer is specified");
    }
    if request.normalizer.is_some() && (request.tokenizer.is_some() || request.analyzer.is_some()) {
        failures.push("tokenizer/analyze should be null if normalizer is specified");
    }
    if request.analyzer.is_some() && components {
        failures.push("cannot define extra components on a named analyzer");
    }
    if request.normalizer.is_some() && components {
        failures.push("cannot define extra components on a named normalizer");
    }
    if failures.is_empty() {
        return Ok(());
    }
    let mut listed = String::new();
    for (n, failure) in failures.iter().enumerate() {
        let _ = write!(listed, "{}: {failure};", n + 1);
    }
    Err(IndexError::of(
        ErrorKind::ActionRequestValidationException,
        format!("Validation Failed: {listed}"),
    ))
}

fn x_content(node: &Node, what: &str) -> IndexError {
    IndexError::x_content(node.pos, PARSER, what, None)
}

fn wrong_type(node: &Node, name: &str) -> IndexError {
    x_content(
        node,
        &format!("{name} doesn't support values of type: {}", node.token()),
    )
}

fn string(node: &Node, name: &str) -> Result<String, IndexError> {
    node.as_str()
        .map(str::to_owned)
        .ok_or_else(|| wrong_type(node, name))
}

/// A string, number or boolean as text, as OpenSearch's parser reads an array item where it wants a string.
fn scalar(node: &Node) -> Option<String> {
    match &node.kind {
        Kind::String(text) => Some(text.clone()),
        Kind::Number(number) => Some(number.to_string()),
        Kind::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

/// One string or an array of them.
fn strings(node: &Node, name: &str) -> Result<Vec<String>, IndexError> {
    match &node.kind {
        Kind::String(text) => Ok(vec![text.clone()]),
        Kind::Array(items) => items
            .iter()
            .map(|item| scalar(item).ok_or_else(|| wrong_type(item, name)))
            .collect(),
        _ => Err(wrong_type(node, name)),
    }
}

fn component(node: &Node, name: &str) -> Result<Component, IndexError> {
    match node.to_value() {
        Value::Object(settings) => Ok(Component::Anonymous(settings)),
        _ => string(node, name).map(Component::Named),
    }
}

fn components(node: &Node, name: &str) -> Result<Vec<Component>, IndexError> {
    match &node.kind {
        Kind::Array(items) => items.iter().map(|item| component(item, name)).collect(),
        _ => Ok(vec![component(node, name)?]),
    }
}

fn boolean(node: &Node) -> Result<bool, IndexError> {
    match &node.kind {
        Kind::Bool(flag) => Ok(*flag),
        Kind::String(text) if text == "true" => Ok(true),
        Kind::String(text) if text == "false" => Ok(false),
        _ => {
            let shown = scalar(node).unwrap_or_else(|| node.to_value().to_string());
            Err(
                x_content(node, "failed to parse field [explain]").with_caused_by(
                    IndexError::illegal_argument(format!(
                        "Failed to parse value [{shown}] as only [true] or [false] are allowed."
                    )),
                ),
            )
        }
    }
}

#[cfg(test)]
mod tests;
