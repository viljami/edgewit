//! Reads a `script_score` query, with OpenSearch's errors.

use serde_json::{Map, Value};

use super::{Runs, Script, ScriptScore};
use crate::{
    error::{ErrorKind, IndexError},
    java_number,
    json_tree::{Field, Kind, Node, Pos},
    painless,
    search::{
        compile::text,
        params,
        query::{self, Query, not_negative, object},
    },
    suggest,
};

const NAME: &str = "script_score";

/// Parses `{"script_score": {"query": {…}, "script": {"lang": "knn", "source": "knn_score", "params": {…}}}}`.
///
/// # Errors
///
/// OpenSearch's for parameters that are missing, unknown or of another type, and Edgewit's for other languages.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let (mut inner, mut script) = (None, None);
    let (mut min_score, mut boost) = (None, 1.0);
    for param in object(NAME, body)? {
        match param.name.as_str() {
            "query" if !matches!(param.value.kind, Kind::Object(_)) => {
                return Err(params::refused(NAME, param));
            }
            "query" => {
                let query = query::parse(&param.value);
                inner = Some(query.map_err(|err| {
                    let pos = err.position().unwrap_or(param.value.pos);
                    wrapped(param, pos, err)
                })?);
            }
            "script" => script = Some(self::script(param)?),
            "min_score" => min_score = Some(float(param)?),
            "boost" => boost = float(param)?,
            "_name" => {}
            _ => {
                return Err(suggest::unknown_field(NAME, param));
            }
        }
    }
    let missing = |names: &str| IndexError::illegal_argument(format!("Required [{names}]"));
    let (query, script) = match (inner, script) {
        (Some(query), Some(script)) => (query, script),
        (None, None) => return Err(missing("query, script")),
        (None, _) => return Err(missing("query")),
        (_, None) => return Err(missing("script")),
    };
    let boost = not_negative(NAME, boost).map_err(|cause| {
        let what = format!("Failed to build [{NAME}] after last required field arrived");
        IndexError::of(ErrorKind::XContentParseException, what).with_caused_by(cause)
    })?;
    Ok(Query::ScriptScore(Box::new(ScriptScore {
        query,
        script,
        min_score,
        boost,
    })))
}

fn script(param: &Field) -> Result<Runs, IndexError> {
    let Some(fields) = param.value.fields() else {
        return Err(unfit(param));
    };
    let is_knn = |field: &Field| field.name == "lang" && field.value.as_text() == "knn";
    if fields.iter().any(is_knn) {
        return knn(param, fields).map(Runs::Knn);
    }
    let read = painless::read(&param.value);
    let script = read.map_err(|why| wrapped(param, why.at, *why.error))?;
    Ok(Runs::Painless(script))
}

fn knn(param: &Field, fields: &[Field]) -> Result<Script, IndexError> {
    let mut script = Script {
        lang: String::new(),
        source: String::new(),
        params: Map::new(),
    };
    let mut named = false;
    for field in fields {
        let value = field.value.to_value();
        match (field.name.as_str(), value) {
            ("lang", value) => script.lang = text(&value),
            ("source" | "id", value) => {
                script.source = text(&value);
                named = true;
            }
            ("params", Value::Object(params)) => script.params = params,
            ("options" | "params", _) => {}
            (_, _) => {
                let cause = suggest::unknown_field("script", field);
                return Err(wrapped(param, field.pos, cause));
            }
        }
    }
    if named {
        return Ok(script);
    }
    let why = "must specify either [source] for an inline script or [id] for a stored script";
    Err(wrapped(
        param,
        param.value.end,
        IndexError::illegal_argument(why),
    ))
}

/// `cause` as why `param` could not be read, at `pos`.
fn wrapped(param: &Field, pos: Pos, cause: IndexError) -> IndexError {
    let why = format!("failed to parse field [{}]", param.name);
    IndexError::x_content(pos, NAME, &why, Some(cause))
}

/// The error for a value of a type that `param` does not take.
fn unfit(param: &Field) -> IndexError {
    let (name, token) = (&param.name, param.value.token());
    let why = format!("{name} doesn't support values of type: {token}");
    IndexError::x_content(param.value.pos, NAME, &why, None)
}

fn float(param: &Field) -> Result<f32, IndexError> {
    if !matches!(param.value.kind, Kind::Number(_) | Kind::String(_)) {
        return Err(unfit(param));
    }
    let given = text(&param.value.to_value());
    java_number::parse_float(&given).ok_or_else(|| {
        let cause = IndexError::number_format(&given);
        wrapped(param, param.value.pos, cause)
    })
}
