//! The `contexts` of a `completion` field: a category or a place that each of its texts belongs to.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/autocomplete/#context-suggester>

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    analysis::params,
    error::{ErrorKind, IndexError},
    geo,
    mapping::{FieldType, Mappings, Properties},
};

/// The geohash length of a `geo` context that names none.
const PRECISION: i32 = 6;
/// The most contexts of a field, whatever OpenSearch's error for more says.
const MOST: usize = 255;

/// One of the contexts of a field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextField {
    pub name: String,
    pub kind: ContextKind,
    /// The field of the document that has its values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextKind {
    Category,
    /// Cells of the Earth with a geohash of this length.
    Geo(i32),
}

impl ContextKind {
    /// How many letters its geohashes have.
    #[must_use]
    pub fn length(self) -> usize {
        match self {
            Self::Category => 0,
            Self::Geo(precision) => usize::try_from(precision).unwrap_or(0),
        }
    }
}

/// Reads the parameter `contexts`: one or a list.
///
/// # Errors
///
/// OpenSearch's errors for a context without a name or a type, of another type, or with a parameter it does not have.
pub fn parse(value: &Value) -> Result<Vec<ContextField>, IndexError> {
    let neither = || IndexError::parse("expected a list or an entry of context mapping");
    match value {
        Value::Array(items) if items.is_empty() => {
            Err(IndexError::parse("expected at least one context mapping"))
        }
        Value::Array(items) if items.len() > MOST => Err(IndexError::illegal_argument(format!(
            "Maximum of 10 context types are supported was: {}",
            items.len()
        ))),
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::Object(params) => context(params),
                _ => Err(neither()),
            })
            .collect(),
        Value::Object(params) => Ok(vec![context(params)?]),
        _ => Err(neither()),
    }
}

fn context(params: &Map<String, Value>) -> Result<ContextField, IndexError> {
    let required = |param: &str| match params.get(param) {
        None | Some(Value::Null) => Err(IndexError::parse(format!(
            "missing [{param}] in context mapping"
        ))),
        Some(value) => Ok(params::text(value)),
    };
    let (name, kind) = (required("name")?, required("type")?);
    let is_geo = kind.eq_ignore_ascii_case("geo");
    if !is_geo && !kind.eq_ignore_ascii_case("category") {
        let reason = format!("No context type for [{kind}]");
        return Err(IndexError::illegal_argument(reason));
    }
    let unknown = params.iter().filter(|(param, _)| match param.as_str() {
        "name" | "type" | "path" => false,
        "precision" => !is_geo,
        _ => true,
    });
    let unknown: Vec<String> = unknown
        .map(|(param, value)| format!(" [{param} : {}]", params::text(value)))
        .collect();
    if !unknown.is_empty() {
        return Err(IndexError::mapper_parsing(format!(
            "Mapping definition for [{name}] has unsupported parameters: {}",
            unknown.concat()
        )));
    }
    let given = |param: &str| params.get(param).filter(|value| !value.is_null());
    let kind = if is_geo {
        ContextKind::Geo(given("precision").map_or(Ok(PRECISION), precision)?)
    } else {
        ContextKind::Category
    };
    Ok(ContextField {
        name,
        kind,
        path: given("path").map(params::text),
    })
}

/// The geohash length that `value` stands for: a whole number is one, and any other number or text a distance.
fn precision(value: &Value) -> Result<i32, IndexError> {
    if let Some(length) = value.as_i64() {
        let length = i32::try_from(length).ok();
        return length.ok_or_else(|| IndexError::number_format(&params::text(value)));
    }
    let text = params::text(value);
    let metres = geo::metres(&text).ok_or_else(|| IndexError::number_format(&text))?;
    let length = geo::hash::length_for(metres);
    // The cells are as large as the distance at most.
    let shorter = geo::hash::diagonal(length) < metres;
    let length = if shorter { (length - 1).max(1) } else { length };
    Ok(i32::try_from(length).unwrap_or(PRECISION))
}

/// `contexts` as `GET /{index}/_mapping` shows them.
pub fn render(contexts: &[ContextField]) -> Value {
    let shown = contexts.iter().map(|context| {
        let mut out = json!({"name": context.name});
        match context.kind {
            ContextKind::Category => out["type"] = "CATEGORY".into(),
            ContextKind::Geo(precision) => {
                out["type"] = "GEO".into();
                out["precision"] = precision.into();
            }
        }
        if let Some(path) = &context.path {
            out["path"] = path.as_str().into();
        }
        out
    });
    shown.collect()
}

/// Checks that the `geo` contexts of `mappings` name fields with points.
///
/// # Errors
///
/// OpenSearch's `parse_exception` naming the first one that does not.
pub fn check(mappings: &Mappings) -> Result<(), IndexError> {
    fields_in(&mappings.properties, &mut |context| {
        let (ContextKind::Geo(_), Some(path)) = (context.kind, &context.path) else {
            return Ok(());
        };
        let name = &context.name;
        let reason = match crate::fields::lookup(mappings, path) {
            Some(FieldType::GeoPoint) => return Ok(()),
            None | Some(FieldType::Object(_)) => format!(
                "field [{path}] referenced in context [{name}] is not defined in the mapping"
            ),
            Some(field) => format!(
                "field [{path}] referenced in context [{name}] must be mapped to geo_point, found [{}]",
                field.name()
            ),
        };
        Err(IndexError::of(ErrorKind::ParseException, reason))
    })
}

fn fields_in(
    properties: &Properties,
    check: &mut impl FnMut(&ContextField) -> Result<(), IndexError>,
) -> Result<(), IndexError> {
    for field in properties.values() {
        match field {
            FieldType::Object(inner) => fields_in(inner, check)?,
            FieldType::Text(text) => fields_in(&text.fields, check)?,
            FieldType::Completion(field) => field.contexts.iter().try_for_each(&mut *check)?,
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
