//! The body of an upload, read as OpenSearch's plugin reads it.

mod limits;

use axum::http::StatusCode;
use edgewit_core::{
    error::IndexError,
    ingest::java::{to_string, type_name},
};
use serde_json::{Map, Value};

pub(super) use self::limits::Limits;
use crate::error::OpenSearchError;

/// The most features of one upload.
const MOST: usize = 10_000;

/// The field of the shapes, when nobody names it.
const FIELD: &str = "location";

pub(super) type Object = Map<String, Value>;

/// What an upload asks for.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Content {
    pub index: String,
    /// The field that gets the shapes.
    pub field: String,
    /// Its type in a new index.
    pub kind: String,
    /// At least one.
    pub features: Vec<Feature>,
}

/// One feature, which becomes a document.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Feature {
    pub id: Option<String>,
    pub source: Object,
}

/// An error that OpenSearch answers with a 500, although the request is what is wrong.
fn server_error(kind: &'static str, reason: &str) -> OpenSearchError {
    OpenSearchError::plugin(StatusCode::INTERNAL_SERVER_ERROR, kind, reason.to_owned())
}

fn is_missing(value: Option<&Value>) -> bool {
    value.is_none_or(Value::is_null)
}

/// The text `key` of `object`, unless it is missing or blank.
fn text(object: &Object, key: &str) -> Result<Option<String>, OpenSearchError> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone()).filter(|text| !text.trim().is_empty())),
        Some(other) => Err(not_a("String", other)),
    }
}

fn not_a(wanted: &str, value: &Value) -> OpenSearchError {
    OpenSearchError::illegal_argument(format!(
        "{} is not an instance of {wanted}, but of type [ {} ]",
        to_string(value),
        type_name(value)
    ))
}

fn object(value: Value) -> Result<Object, OpenSearchError> {
    match value {
        Value::Object(object) => Ok(object),
        Value::Null => Err(server_error("null_pointer_exception", "input is null")),
        other => Err(not_a("Map", &other)),
    }
}

/// The features that `data`, a feature or a collection of them, has: none when it is something else.
fn features(data: Value) -> Result<Vec<Object>, OpenSearchError> {
    let mut data = object(data)?;
    if is_missing(data.get("type")) {
        return Err(server_error(
            "null_pointer_exception",
            "type cannot be null",
        ));
    }
    let kind = text(&data, "type")?.unwrap_or_default();
    if kind.eq_ignore_ascii_case("Feature") {
        return Ok(vec![data]);
    }
    if !kind.eq_ignore_ascii_case("FeatureCollection") {
        return Ok(Vec::new());
    }
    match data.remove("features") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(features)) => features.into_iter().map(object).collect(),
        Some(other) => Err(OpenSearchError::illegal_argument(format!(
            "features is not an instance of type List, but of type [ {} ]",
            type_name(&other)
        ))),
    }
}

impl Content {
    /// Reads `body`, whose shapes may have as much as `limits` say.
    ///
    /// # Errors
    ///
    /// Those of OpenSearch, with its statuses.
    pub fn read(body: &[u8], limits: Limits) -> Result<Self, OpenSearchError> {
        if body.is_empty() {
            let why = "request body or source parameter is required";
            return Err(IndexError::parse(why).into());
        }
        let Ok(Value::Object(mut body)) = serde_json::from_slice(body) else {
            return Err(IndexError::parse("Failed to parse content to map").into());
        };
        let needed = |key: &str| {
            text(&body, key)?.ok_or_else(|| {
                OpenSearchError::illegal_argument(format!("field [ {key} ] cannot be empty"))
            })
        };
        let index = needed("index")?;
        let field = text(&body, "field")?.unwrap_or_else(|| FIELD.to_owned());
        let kind = needed("type")?;
        let data = match body.remove("data") {
            Some(Value::Array(data)) => data,
            None | Some(Value::Null) => {
                let why = "field [ data ] cannot be empty";
                return Err(server_error("null_pointer_exception", why));
            }
            Some(other) => return Err(not_a("List", &other)),
        };
        let mut found = Vec::new();
        for data in data {
            found.extend(features(data)?);
        }
        if found.len() > MOST {
            return Err(OpenSearchError::illegal_argument(format!(
                "Received {} features, but, cannot upload more than {MOST} features",
                found.len()
            )));
        }
        for feature in &found {
            match feature.get("geometry") {
                None | Some(Value::Null) => {}
                Some(Value::Object(geometry)) => limits.check(geometry)?,
                Some(other) => return Err(not_a("Map", other)),
            }
        }
        if found.is_empty() {
            let why = "No valid features are available to index";
            return Err(server_error("illegal_state_exception", why));
        }
        let with_id = |source: Object| {
            let id = text(&source, "id")?;
            Ok(Feature { id, source })
        };
        let features = found.into_iter().map(with_id);
        Ok(Self {
            index,
            field,
            kind,
            features: features.collect::<Result<_, OpenSearchError>>()?,
        })
    }
}

#[cfg(test)]
mod tests;
