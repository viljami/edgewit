//! Reads a `distance_feature` query, with the errors of OpenSearch's object parsers.

use num_traits::AsPrimitive;

use super::{DistanceFeature, Origin};
use crate::{
    error::IndexError,
    geo::{self, Refusal},
    java_number,
    json_tree::{Field, Kind, Node},
    search::query::{Query, not_negative, object},
};

const NAME: &str = "distance_feature";

/// Parses `distance_feature`: a `field`, an `origin` and a `pivot`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown parameter and a bad value, its `parse_exception` for an
/// `origin` that is no place, and its `illegal_argument_exception` for a missing parameter.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let (mut field, mut origin, mut pivot, mut boost) = (None, None, None, 1.0);
    for param in object(NAME, body)? {
        match param.name.as_str() {
            "field" => field = Some(text(param)?),
            "origin" => origin = Some(place(param)?),
            "pivot" => pivot = Some(text(param)?),
            "_name" => drop(text(param)?),
            "boost" => boost = weight(param)?,
            _ => {
                let what = format!("unknown field [{}]", param.name);
                return Err(IndexError::x_content(param.pos, NAME, &what, None));
            }
        }
    }
    let given = [
        ("field", field.is_some()),
        ("origin", origin.is_some()),
        ("pivot", pivot.is_some()),
    ];
    if let (Some(field), Some(origin), Some(pivot)) = (field, origin, pivot) {
        return Ok(Query::DistanceFeature(DistanceFeature {
            field,
            origin,
            pivot,
            boost,
        }));
    }
    let missing = given.iter().filter(|(_, is_given)| !is_given);
    let missing: Vec<&str> = missing.map(|(name, _)| *name).collect();
    let why = format!("Required [{}]", missing.join(", "));
    Err(IndexError::illegal_argument(why))
}

/// A date, a number of milliseconds or a place.
fn place(param: &Field) -> Result<Origin, IndexError> {
    match &param.value.kind {
        Kind::String(text) => Ok(Origin::Text(text.clone())),
        Kind::Number(number) => {
            let whole = number.as_i64();
            let whole = whole.or_else(|| number.as_f64()?.trunc().to_string().parse().ok());
            whole.map(Origin::Number).ok_or_else(|| {
                failed(param, IndexError::illegal_argument(format!(
                    "Numeric value ({number}) out of range of `long` (-9223372036854775808 - 9223372036854775807)"
                )))
            })
        }
        Kind::Object(_) | Kind::Array(_) => {
            let read = geo::parse_any(&param.value.to_value());
            read.map(Origin::Place).map_err(|refused| {
                let (Refusal::Malformed(why) | Refusal::OutOfRange(why)) = refused;
                let what = "failed to parse field [origin]";
                IndexError::x_content(param.value.end, NAME, what, None)
                    .rooted_in(IndexError::parse(why))
            })
        }
        _ => Err(wrong_type(param)),
    }
}

fn weight(param: &Field) -> Result<f32, IndexError> {
    let read = match &param.value.kind {
        Kind::Number(number) => number.as_f64().map(AsPrimitive::as_),
        Kind::String(text) => match java_number::parse_float(text) {
            Some(number) => Some(number),
            None => return Err(failed(param, java_number::refusal(text))),
        },
        _ => None,
    };
    let boost = read.ok_or_else(|| wrong_type(param))?;
    not_negative(NAME, boost).map_err(|why| failed(param, why))
}

fn text(param: &Field) -> Result<String, IndexError> {
    let text = param.value.as_str().map(str::to_owned);
    text.ok_or_else(|| wrong_type(param))
}

fn failed(param: &Field, why: IndexError) -> IndexError {
    let what = format!("failed to parse field [{}]", param.name);
    IndexError::x_content(param.value.pos, NAME, &what, Some(why))
}

fn wrong_type(param: &Field) -> IndexError {
    let (name, token) = (&param.name, param.value.token());
    let what = format!("{name} doesn't support values of type: {token}");
    IndexError::x_content(param.value.pos, NAME, &what, None)
}
