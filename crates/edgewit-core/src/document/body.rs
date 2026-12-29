//! The body of an index request: one JSON object, or why it is none.

use serde_json::{Map, Value};

use super::object::Strict;
use crate::error::{ErrorKind, IndexError};

/// The body of an index request as a JSON object.
///
/// # Errors
///
/// OpenSearch's 400s: `parse_exception` for an empty body, `mapper_parsing_exception` ("failed to parse") for
/// anything that is not one JSON object, or in which an object has a name twice. Its cause says what and where.
pub fn parse(body: &[u8]) -> Result<Map<String, Value>, IndexError> {
    if body.is_empty() {
        return Err(IndexError::parse("request body is required"));
    }
    let cause = match serde_json::from_slice(body) {
        Ok(Strict(Value::Object(object))) => return Ok(object),
        Ok(_) => no_object(),
        Err(why) => cause(body, &why),
    };
    Err(IndexError::mapper_parsing("failed to parse").with_caused_by(cause))
}

/// What OpenSearch says of a body that does not begin as an object.
fn no_object() -> IndexError {
    IndexError::of(
        ErrorKind::NotXContentException,
        "Compressor detection can only be called on some xcontent bytes or compressed xcontent bytes",
    )
}

/// Why `body` is not one object. The types are OpenSearch's; so are the texts for what is no object and what follows
/// one. The others are those of Edgewit's parser, with the line and the column.
fn cause(body: &[u8], why: &serde_json::Error) -> IndexError {
    let begins = body.iter().find(|byte| !byte.is_ascii_whitespace());
    if begins != Some(&b'{') {
        return no_object();
    }
    if why.is_eof() {
        return IndexError::of(ErrorKind::UnexpectedEndOfInputException, why.to_string());
    }
    let after = why.to_string().starts_with("trailing characters");
    match token(at(body, why)).filter(|_| after) {
        Some(token) => IndexError::illegal_argument(format!(
            "Malformed content, found extra data after parsing: {token}"
        )),
        None => IndexError::of(ErrorKind::JsonParseException, why.to_string()),
    }
}

/// The byte of `body` where `why` is.
fn at(body: &[u8], why: &serde_json::Error) -> Option<u8> {
    let line = body
        .split(|byte| *byte == b'\n')
        .nth(why.line().checked_sub(1)?)?;
    line.get(why.column().checked_sub(1)?).copied()
}

/// What the parser calls a value that begins with `byte`.
fn token(byte: Option<u8>) -> Option<&'static str> {
    Some(match byte? {
        b'{' => "START_OBJECT",
        b'[' => "START_ARRAY",
        b'"' => "VALUE_STRING",
        b'-' | b'0'..=b'9' => "VALUE_NUMBER",
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
