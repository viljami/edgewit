//! Reads a `rank_feature` query, with the errors of OpenSearch's object parsers.

use super::{Function, RankFeature};
use crate::{
    error::{ErrorKind, IndexError},
    java_number,
    json_tree::{Field, Kind, Node, Pos},
    search::query::{Query, not_negative, object},
};

const NAME: &str = "rank_feature";
/// What OpenSearch's parser of the query calls itself.
const PARSER: &str = "feature";

/// Parses `rank_feature`: a `field`, and one of `saturation`, `log`, `sigmoid` and `linear`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown parameter, a bad value and several functions, and its
/// `illegal_argument_exception` for a missing field.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let (mut field, mut boost) = (None, 1.0);
    let mut functions = Vec::new();
    for param in object(NAME, body)? {
        let value = &param.value;
        match param.name.as_str() {
            "field" => field = Some(text(param)?),
            "_name" => drop(text(param)?),
            "boost" => boost = number(PARSER, param).map_err(|failed| *failed.why)?,
            "saturation" | "log" | "sigmoid" | "linear" => {
                let params = value.fields().ok_or_else(|| wrong_type(PARSER, param))?;
                let read = function(&param.name, params, value.end);
                functions.push(read.map_err(|failed| {
                    let what = format!("failed to parse field [{}]", param.name);
                    IndexError::x_content(failed.at, PARSER, &what, Some(*failed.why))
                })?);
            }
            _ => return Err(unknown(PARSER, param)),
        }
    }
    let Some(field) = field else {
        return Err(IndexError::illegal_argument("Required [field]"));
    };
    let unbuilt = |why| {
        let what = "Failed to build [feature] after last required field arrived";
        IndexError::of(ErrorKind::XContentParseException, what).with_caused_by(why)
    };
    if functions.len() > 1 {
        return Err(unbuilt(IndexError::illegal_argument(
            "Can only specify one of [log], [saturation], [sigmoid] and [linear]",
        )));
    }
    Ok(Query::RankFeature(RankFeature {
        field: field.to_owned(),
        function: functions
            .pop()
            .unwrap_or(Function::Saturation { pivot: None }),
        boost: not_negative(NAME, boost).map_err(unbuilt)?,
    }))
}

/// Why a function was not read, and where the parser stood.
struct Failed {
    at: Pos,
    why: Box<IndexError>,
}

impl Failed {
    fn new(at: Pos, why: IndexError) -> Self {
        Self {
            at,
            why: Box::new(why),
        }
    }
}

fn function(name: &str, params: &[Field], end: Pos) -> Result<Function, Failed> {
    let (mut pivot, mut exponent, mut scaling_factor) = (None, None, None);
    for param in params {
        let out = match (name, param.name.as_str()) {
            ("saturation" | "sigmoid", "pivot") => &mut pivot,
            ("sigmoid", "exponent") => &mut exponent,
            ("log", "scaling_factor") => &mut scaling_factor,
            _ => {
                return Err(Failed::new(param.value.pos, unknown(name, param)));
            }
        };
        *out = Some(number(name, param)?);
    }
    let missing = |names: &str| {
        Failed::new(
            end,
            IndexError::illegal_argument(format!("Required [{names}]")),
        )
    };
    Ok(match name {
        "log" => Function::Log {
            scaling_factor: scaling_factor.ok_or_else(|| missing("scaling_factor"))?,
        },
        "sigmoid" => match (pivot, exponent) {
            (Some(pivot), Some(exponent)) => Function::Sigmoid { pivot, exponent },
            (Some(_), None) => return Err(missing("exponent")),
            (None, Some(_)) => return Err(missing("pivot")),
            (None, None) => return Err(missing("pivot, exponent")),
        },
        "linear" => Function::Linear,
        _ => Function::Saturation { pivot },
    })
}

fn text(param: &Field) -> Result<&str, IndexError> {
    param
        .value
        .as_str()
        .ok_or_else(|| wrong_type(PARSER, param))
}

/// A number, or a text that holds one.
fn number(parser: &str, param: &Field) -> Result<f32, Failed> {
    let at = param.value.pos;
    let read = match &param.value.kind {
        Kind::Number(number) => java_number::parse_float(&number.to_string()),
        Kind::String(text) => {
            let read = java_number::parse_float(text);
            Some(read.ok_or_else(|| {
                let what = format!("failed to parse field [{}]", param.name);
                let why = Some(java_number::refusal(text));
                Failed::new(at, IndexError::x_content(at, parser, &what, why))
            })?)
        }
        _ => None,
    };
    read.ok_or_else(|| Failed::new(at, wrong_type(parser, param)))
}

fn wrong_type(parser: &str, param: &Field) -> IndexError {
    let what = format!(
        "{} doesn't support values of type: {}",
        param.name,
        param.value.token()
    );
    IndexError::x_content(param.value.pos, parser, &what, None)
}

fn unknown(parser: &str, param: &Field) -> IndexError {
    let what = format!("unknown field [{}]", param.name);
    IndexError::x_content(param.pos, parser, &what, None)
}
