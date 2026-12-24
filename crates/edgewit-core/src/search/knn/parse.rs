//! Reads a `knn` query, with OpenSearch's errors.

use serde_json::Value;

use super::{Knn, Limit};
use crate::{
    error::{ErrorKind, IndexError},
    java_number,
    json_tree::{Field, Kind, Node, Pos},
    search::{
        compile::text,
        query::{self, Query, not_negative, object},
    },
    vector::read,
};

const NAME: &str = "knn";

/// The most neighbours that a query may ask for.
const MAX_K: usize = 10_000;

/// The least and the most vectors, for each that is asked for, that OpenSearch may compare at full precision.
const OVERSAMPLE: std::ops::RangeInclusive<f32> = 1.0..=100.0;

/// What is read of a query.
#[derive(Default)]
struct Given {
    vector: Option<Vec<f32>>,
    k: Option<i64>,
    max_distance: Option<f32>,
    min_score: Option<f32>,
    filter: Option<Query>,
    boost: Option<f32>,
    ignore_unmapped: bool,
    expand_nested_docs: bool,
    oversample: Option<f32>,
}

/// Parses `{"knn": {"v": {"vector": [1, 2], "k": 5, "filter": {…}}}}`, with `max_distance` or `min_score` in place of `k`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for a value that a parameter does not take, `illegal_argument_exception` for one
/// out of its range or missing, and those of the filter.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let fields = object(NAME, body)?;
    let Some(field) = fields.first() else {
        return Err(no_vector());
    };
    if let Some(second) = fields.get(1) {
        return Err(IndexError::parsing(
            format!(
                "[{NAME}] query doesn't support multiple fields, found [{}] and [{}]",
                field.name, second.name
            ),
            second.pos,
        ));
    }
    let given = match &field.value.kind {
        Kind::Object(params) => Given::read(params)?,
        Kind::Array(items) => Given {
            vector: Some(alone(items)?),
            ..Given::default()
        },
        _ => {
            return Err(IndexError::of(
                ErrorKind::XContentParseException,
                format!(
                    "[{}:{}] Failed to parse list:  expecting START_ARRAY but got {}",
                    field.value.pos.line,
                    field.value.pos.col,
                    field.value.token()
                ),
            ));
        }
    };
    given.query(&field.name).map(Query::Knn)
}

fn illegal(why: &str) -> IndexError {
    IndexError::illegal_argument(format!("[{NAME}] {why}"))
}

fn no_vector() -> IndexError {
    illegal("field 'vector' requires to be non-null and non-empty")
}

/// The vector of a query that is nothing else.
fn alone(items: &[Node]) -> Result<Vec<f32>, IndexError> {
    if items.is_empty() {
        return Err(no_vector());
    }
    let number = |item: &Node| match &item.kind {
        Kind::Number(_) => read::number(&item.to_value()),
        _ => Err(illegal("field 'vector' requires to be an array of numbers")),
    };
    items.iter().map(number).collect()
}

impl Given {
    fn read(params: &[Field]) -> Result<Self, IndexError> {
        let mut given = Self::default();
        for param in params {
            let value = &param.value;
            match param.name.as_str() {
                "vector" => given.vector = Some(vector(param)?),
                "k" => given.k = Some(whole(param)?),
                "max_distance" => given.max_distance = Some(float(param)?),
                "min_score" => given.min_score = Some(float(param)?),
                "boost" => given.boost = Some(not_negative(NAME, float(param)?)?),
                "ignore_unmapped" => given.ignore_unmapped = flag(param)?,
                "expand_nested_docs" => given.expand_nested_docs = flag(param)?,
                "filter" => {
                    if !matches!(value.kind, Kind::Object(_)) {
                        return Err(unfit(param));
                    }
                    let filter = query::parse(value).map_err(|err| {
                        let pos = err.position().unwrap_or(value.pos);
                        wrapped(param, pos, err)
                    })?;
                    given.filter = Some(filter);
                }
                "method_parameters" => method_parameters(param)?,
                "rescore" => given.oversample = rescore(param)?,
                "_name" => {}
                name => {
                    let why = format!("unknown field [{name}]");
                    return Err(IndexError::x_content(param.pos, NAME, &why, None));
                }
            }
        }
        Ok(given)
    }

    fn query(self, field: &str) -> Result<Knn, IndexError> {
        let vector = self
            .vector
            .ok_or_else(|| illegal("requires query vector"))?;
        let limit = match (self.k, self.max_distance, self.min_score) {
            (Some(k), None, None) => {
                let k = usize::try_from(k).ok().filter(|k| (1..=MAX_K).contains(k));
                Limit::Nearest(k.ok_or_else(|| {
                    illegal(&format!("requires k to be in the range (0, {MAX_K}]"))
                })?)
            }
            (None, Some(distance), None) => Limit::Distance(distance),
            (None, None, Some(score)) if score > 0.0 => Limit::Score(score),
            (None, None, Some(_)) => return Err(illegal("requires minScore to be greater than 0")),
            _ => {
                return Err(illegal(
                    "requires exactly one of k, distance or score to be set",
                ));
            }
        };
        Ok(Knn {
            field: field.to_owned(),
            vector,
            limit,
            filter: self.filter.map(Box::new),
            ignore_unmapped: self.ignore_unmapped,
            expand_nested_docs: self.expand_nested_docs,
            oversample: self.oversample,
            boost: self.boost.unwrap_or(1.0),
        })
    }
}

/// `cause` as why `param` could not be read, at `pos`.
fn wrapped(param: &Field, pos: Pos, cause: IndexError) -> IndexError {
    let why = format!("failed to parse field [{}]", param.name);
    IndexError::x_content(pos, NAME, &why, Some(cause))
}

/// The error for a value of a type that `param` does not take.
fn unfit(param: &Field) -> IndexError {
    let why = format!(
        "{} doesn't support values of type: {}",
        param.name,
        param.value.token()
    );
    IndexError::x_content(param.value.pos, NAME, &why, None)
}

fn vector(param: &Field) -> Result<Vec<f32>, IndexError> {
    let items = match &param.value.kind {
        Kind::Array(items) => items.as_slice(),
        Kind::Number(_) | Kind::String(_) => std::slice::from_ref(&param.value),
        _ => return Err(unfit(param)),
    };
    if items.is_empty() {
        return Err(wrapped(param, param.value.end, no_vector()));
    }
    let number =
        |item: &Node| read::number(&item.to_value()).map_err(|err| wrapped(param, item.pos, err));
    items.iter().map(number).collect()
}

/// A number, or a text that holds one, read by `read`.
fn number<T>(param: &Field, read: impl Fn(&str) -> Option<T>) -> Result<T, IndexError> {
    if !matches!(param.value.kind, Kind::Number(_) | Kind::String(_)) {
        return Err(unfit(param));
    }
    let given = text(&param.value.to_value());
    read(&given).ok_or_else(|| {
        let cause = IndexError::number_format(&given);
        wrapped(param, param.value.pos, cause)
    })
}

fn float(param: &Field) -> Result<f32, IndexError> {
    number(param, java_number::parse_float)
}

/// A whole number, or the whole part of another.
fn whole(param: &Field) -> Result<i64, IndexError> {
    use num_traits::AsPrimitive;
    number(param, |text| {
        java_number::parse_double(text).map(|number| number.trunc().as_())
    })
}

fn flag(param: &Field) -> Result<bool, IndexError> {
    match param.value.to_value() {
        Value::Bool(flag) => Ok(flag),
        Value::String(text) if text == "true" => Ok(true),
        Value::String(text) if text == "false" => Ok(false),
        Value::String(text) => {
            let why =
                format!("Failed to parse value [{text}] as only [true] or [false] are allowed.");
            let cause = IndexError::illegal_argument(why);
            Err(wrapped(param, param.value.pos, cause))
        }
        _ => Err(unfit(param)),
    }
}

/// Checks what tunes the structures that OpenSearch searches, and Edgewit does not have.
fn method_parameters(param: &Field) -> Result<(), IndexError> {
    let Some(fields) = param.value.fields() else {
        return Err(unfit(param));
    };
    let refused = |why: &str| {
        let end = param.value.end;
        wrapped(param, end, IndexError::parsing(why, end))
    };
    if fields.is_empty() {
        return Err(refused("method_parameters cannot be empty"));
    }
    for field in fields {
        let name = field.name.as_str();
        if !["ef_search", "nprobes"].contains(&name) {
            return Err(refused(&format!(
                "[{NAME}] unknown method parameter found [{name}]"
            )));
        }
        let value =
            whole(field).map_err(|_| refused(&format!("{name} value must be an integer")))?;
        if value < 1 {
            return Err(illegal(&format!(
                "errors in method parameter [Validation Failed: 1: Validation Failed: 1: {name} should be greater than 0;;]"
            )));
        }
    }
    Ok(())
}

/// How many vectors to compare in full for each that is asked for, when they were first compared in short.
fn rescore(param: &Field) -> Result<Option<f32>, IndexError> {
    let fields = match &param.value.kind {
        Kind::Bool(_) => return Ok(None),
        Kind::Object(fields) => fields,
        _ => return Err(unfit(param)),
    };
    let mut oversample = None;
    for field in fields {
        if field.name != "oversample_factor" {
            let why = format!("unknown field [{}]", field.name);
            let cause = IndexError::x_content(field.pos, "rescore", &why, None);
            return Err(wrapped(param, field.value.pos, cause));
        }
        let factor = float(field)?;
        let why = if factor < *OVERSAMPLE.start() {
            format!("less than [{:.6}]", OVERSAMPLE.start())
        } else if factor > *OVERSAMPLE.end() {
            format!("more than [{:.6}]", OVERSAMPLE.end())
        } else {
            oversample = Some(factor);
            continue;
        };
        return Err(illegal(&format!(
            "errors in rescore parameter [Validation Failed: 1: Oversample factor [{factor:.6}] cannot be {why};]"
        )));
    }
    Ok(oversample)
}

#[cfg(test)]
mod tests;
