//! Numbers and flags as OpenSearch's JSON parser reads them, also from texts, with its errors. Each tells where it was read.

use num_traits::AsPrimitive;

pub use super::params::text;

use super::params::not_a_flag;
use crate::{
    error::{ErrorKind, IndexError},
    if_match, java_number,
    json_tree::{Field, Kind, Node, Pos},
};

/// A number as `floatValue` reads it.
///
/// # Errors
///
/// `number_format_exception` for a text that is no number, `input_coercion_exception` for any other value.
pub fn float(node: &Node) -> Result<f32, IndexError> {
    let read = match node.kind {
        Kind::Number(_) | Kind::String(_) => {
            let text = node.as_text();
            java_number::parse_float(&text).ok_or_else(|| java_number::refusal(&text))
        }
        _ => Err(not_numeric(node)),
    };
    read.map_err(|error| error.read_at(node.pos))
}

/// A number as `doubleValue` reads it.
///
/// # Errors
///
/// Those of [`float`].
pub fn double(node: &Node) -> Result<f64, IndexError> {
    let read = match node.kind {
        Kind::Number(_) | Kind::String(_) => {
            let text = node.as_text();
            java_number::parse_double(&text).ok_or_else(|| java_number::refusal(&text))
        }
        _ => Err(not_numeric(node)),
    };
    read.map_err(|error| error.read_at(node.pos))
}

/// A number without what is after its point, as `intValue` reads it.
///
/// # Errors
///
/// Those of [`float`], and one for a number out of the range of an `int`.
pub fn int(node: &Node) -> Result<i32, IndexError> {
    let text = node.as_text();
    let is_text = matches!(node.kind, Kind::String(_));
    let number = match node.kind {
        Kind::Number(_) | Kind::String(_) => {
            java_number::parse_double(&text).ok_or_else(|| java_number::refusal(&text))
        }
        _ => Err(not_numeric(node)),
    };
    let (least, most) = (i32::MIN, i32::MAX);
    let read = number.and_then(|number| {
        if number.is_nan() || (f64::from(least)..=f64::from(most)).contains(&number) {
            Ok(number.as_())
        } else if is_text {
            let why = format!("Value [{text}] is out of range for an integer");
            Err(IndexError::illegal_argument(why))
        } else {
            let why = format!("Numeric value ({text}) out of range of `int` ({least} - {most})");
            Err(coercion(why))
        }
    });
    read.map_err(|error| error.read_at(node.pos))
}

/// What `node` has of another kind than the token `expected`.
#[must_use]
pub fn misplaced(expected: &str, node: &Node) -> IndexError {
    mistaken(expected, node.token(), node.pos)
}

/// The error for the token `found` where `expected` belongs.
#[must_use]
pub fn mistaken(expected: &str, found: &str, at: Pos) -> IndexError {
    let what =
        format!("Failed to parse object: expecting token of type [{expected}] but found [{found}]");
    IndexError::parsing(what, at)
}

/// The fields of an object.
///
/// # Errors
///
/// `parsing_exception` for any other value.
pub fn object(node: &Node) -> Result<&[Field], IndexError> {
    node.fields().ok_or_else(|| misplaced("START_OBJECT", node))
}

/// The values of a list.
///
/// # Errors
///
/// `parsing_exception` for any other value.
pub fn list(node: &Node) -> Result<&[Node], IndexError> {
    match &node.kind {
        Kind::Array(items) => Ok(items),
        _ => Err(misplaced("START_ARRAY", node)),
    }
}

/// A number without what is after its point, as `longValue` reads it.
///
/// # Errors
///
/// `illegal_argument_exception` for a text that is no number, `input_coercion_exception` for any other value.
pub fn long(node: &Node) -> Result<i64, IndexError> {
    let read = match node.kind {
        Kind::Number(_) | Kind::String(_) => if_match::long(&node.to_value()),
        _ => Err(not_numeric(node)),
    };
    read.map_err(|error| error.read_at(node.pos))
}

/// A flag as `booleanValue` reads it: an empty text says no.
///
/// # Errors
///
/// `illegal_argument_exception` for a text that is no flag, `input_coercion_exception` for any other value.
pub fn flag(node: &Node) -> Result<bool, IndexError> {
    let read = match &node.kind {
        Kind::Bool(flag) => Ok(*flag),
        Kind::String(text) => match text.as_str() {
            "true" => Ok(true),
            "false" | "" => Ok(false),
            _ => Err(not_a_flag(text)),
        },
        _ => Err(coercion(format!(
            "Current token ({}) not of boolean type",
            token(node)
        ))),
    };
    read.map_err(|error| error.read_at(node.pos))
}

fn not_numeric(node: &Node) -> IndexError {
    coercion(format!(
        "Current token ({}) not numeric, cannot use numeric value accessors",
        token(node)
    ))
}

/// The name of the token at the start of `node`, of which there are more than [`Node::token`] tells apart.
fn token(node: &Node) -> &'static str {
    match &node.kind {
        Kind::Bool(true) => "VALUE_TRUE",
        Kind::Bool(false) => "VALUE_FALSE",
        Kind::Number(number) if number.is_f64() => "VALUE_NUMBER_FLOAT",
        Kind::Number(_) => "VALUE_NUMBER_INT",
        _ => node.token(),
    }
}

/// The error of the parser under OpenSearch's own, which it causes once more.
fn coercion(why: String) -> IndexError {
    let error = IndexError::of_kind(ErrorKind::InputCoercionException, why);
    let cause = error.clone();
    error.with_caused_by(cause)
}

#[cfg(test)]
mod tests;
