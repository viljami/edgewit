//! `wrapper`: a query as the Base64 of its JSON, for clients that have the query as a text.
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/wrapper/>

mod base64;

use std::cell::Cell;

use super::{
    query::{self, Query, object},
    request::first_value,
};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Kind, Node},
};

/// How many `wrapper`s may be inside each other. Each may nest as deep as a whole request, so a hostile one could
/// exhaust the stack.
const MAX_DEPTH: usize = 3;

thread_local! {
    /// How many `wrapper`s are around the query that is parsed.
    static DEPTH: Cell<usize> = const { Cell::new(0) };
}

/// Parses `{"wrapper": {"query": "eyJtYXRjaF9hbGwiOnt9fQ=="}}`. What follows the query in the text is ignored.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for other parameters, `json_parse_exception` for what is no Base64 or no JSON,
/// `illegal_argument_exception` for no text, `x_content_parse_exception` for no object, and those of the query.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let params = object("wrapper", body)?;
    let Some(param) = params.first() else {
        return Err(IndexError::parsing("[wrapper] query malformed", body.end));
    };
    if param.name != "query" {
        let reason = format!(
            "[wrapper] query malformed, expected `query` but was {}",
            param.name
        );
        return Err(IndexError::parsing(reason, param.pos));
    }
    let Kind::String(text) = &param.value.kind else {
        let found = match &param.value.kind {
            Kind::Number(number) if number.is_f64() => "VALUE_NUMBER_FLOAT",
            Kind::Number(_) => "VALUE_NUMBER_INT",
            Kind::Bool(true) => "VALUE_TRUE",
            Kind::Bool(false) => "VALUE_FALSE",
            _ => param.value.token(),
        };
        return Err(not_json(format!(
            "Current token ({found}) not VALUE_STRING or VALUE_EMBEDDED_OBJECT, cannot access as binary"
        )));
    };
    let json = base64::decode(text).map_err(|why| not_json(why).read_at(param.value.pos))?;
    if let Some(second) = params.get(1) {
        let reason = "[wrapper] malformed query, expected [END_OBJECT] but found [FIELD_NAME]";
        return Err(IndexError::parsing(reason, second.pos));
    }
    if json.is_empty() {
        let reason = "query source text cannot be null or empty";
        return Err(IndexError::illegal_argument(reason));
    }
    wrapped(&json)
}

fn wrapped(json: &[u8]) -> Result<Query, IndexError> {
    let found = if json.trim_ascii_start().starts_with(b"{") {
        let text = std::str::from_utf8(json).map_err(|err| not_json(err.to_string()))?;
        first_value(text)?
    } else {
        None
    };
    let Some(node) = found else {
        let reason = "Failed to derive xcontent";
        return Err(IndexError::of(ErrorKind::XContentParseException, reason));
    };
    let depth = DEPTH.get();
    if depth == MAX_DEPTH {
        let reason = format!("[wrapper] more than {MAX_DEPTH} are inside each other");
        return Err(IndexError::illegal_argument(reason));
    }
    DEPTH.set(depth + 1);
    let query = query::parse(&node);
    DEPTH.set(depth);
    query
}

fn not_json(reason: String) -> IndexError {
    IndexError::of(ErrorKind::JsonParseException, reason)
}

#[cfg(test)]
mod tests;
