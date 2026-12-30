//! `derived`: fields whose values a script makes of a document as a search asks for them, given by the mapping or by the
//! search itself (ADR 0503).
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/derived/>

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{
    DEFAULT_DATE_FORMAT, FieldType, Mappings, Properties, TextField,
    given::{flag, java_class, null},
};
use crate::{
    document::preview,
    error::{ErrorKind, IndexError},
    fields, painless,
};

/// The type, as OpenSearch names it.
pub const DERIVED: &str = "derived";

/// Derived fields by name.
pub type DerivedFields = BTreeMap<String, Derived>;

/// A derived field.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Derived {
    #[serde(rename = "type")]
    pub kind: String,
    /// What gives the values, as OpenSearch shows it. A field without one is refused once a search needs it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script: Option<Value>,
    /// The types of the fields below one of the type `object`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub properties: Option<BTreeMap<String, String>>,
    /// The `text` field whose words tell which documents are worth a run of the script.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefilter_field: Option<String>,
    /// How dates are shown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Whether a document for which the script fails just does not match; if not given, the setting of the index says it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ignore_malformed: Option<bool>,
    /// Shown, as in OpenSearch, which copies nothing either.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub copy_to: Vec<String>,
    /// Whether a search brought it, and not the mapping.
    #[serde(skip)]
    pub of_search: bool,
}

impl Mappings {
    /// Whether the value of a document at `path` is that of a derived field.
    #[must_use]
    pub fn derives(&self, path: &str) -> bool {
        !self.derived.is_empty()
            && path
                .split('.')
                .next()
                .is_some_and(|name| self.derived.contains_key(name))
    }
}

/// The fields that `value`, the `derived` of a mapping or of a search, defines.
///
/// # Errors
///
/// OpenSearch's `mapper_parsing_exception` and `illegal_argument_exception`, and Edgewit's for a name with a dot.
pub fn parse(value: &Value) -> Result<DerivedFields, IndexError> {
    let given = match value {
        Value::Object(given) => given,
        Value::Array(items) if items.is_empty() => return Ok(DerivedFields::new()),
        _ => return Err(IndexError::parse("derived must be a map type")),
    };
    let mut read = DerivedFields::new();
    for (name, field) in given {
        match field {
            Value::Object(params) => {
                check_name(name)?;
                read.insert(name.clone(), one(name, params)?);
            }
            Value::Array(items) if items.is_empty() => {}
            _ => {
                return Err(IndexError::mapper_parsing(format!(
                    "Expected map for property [derived_fields] on field [{name}] but got a class java.lang.String"
                )));
            }
        }
    }
    Ok(read)
}

fn check_name(name: &str) -> Result<(), IndexError> {
    if name.split('.').all(str::is_empty) && !name.is_empty() {
        let why = format!("Invalid field name {name}");
        return Err(IndexError::mapper_parsing(why));
    }
    if name.is_empty() {
        return Err(IndexError::illegal_argument("name cannot be empty string"));
    }
    if name.contains('.') {
        return Err(IndexError::mapper_parsing(format!(
            "the derived field [{name}] is not supported by Edgewit: give an [object] with [properties] for a name with a dot"
        )));
    }
    if fields::is_reserved(name) {
        let why = format!("Field [{name}] is defined more than once");
        return Err(IndexError::mapper_parsing(why));
    }
    Ok(())
}

fn one(name: &str, params: &Map<String, Value>) -> Result<Derived, IndexError> {
    let kind = match params.get("type") {
        None => "",
        Some(Value::String(kind)) => kind,
        Some(Value::Null) => return Err(null("type", name, "null")),
        Some(other) => return Err(not_a(&java_name(other), "java.lang.String")),
    };
    let mut read = Derived {
        kind: kind.to_owned(),
        ..Derived::default()
    };
    for (param, value) in params {
        match (param.as_str(), value) {
            ("type" | "fields" | "meta", _) => {}
            (
                "script" | "properties" | "prefilter_field" | "format" | "ignore_malformed"
                | "copy_to",
                Value::Null,
            ) => return Err(null(param, name, kind)),
            ("script", _) => {
                let script = painless::node(&value.to_string())?;
                let script = painless::read_loosely(&script)?;
                read.script = script.map(|script| script.render());
            }
            ("properties", _) => read.properties = Some(properties(name, value)?),
            ("prefilter_field", _) => read.prefilter_field = Some(preview(value)),
            ("format", _) => {
                read.format = Some(preview(value)).filter(|format| format != DEFAULT_DATE_FORMAT);
            }
            ("ignore_malformed", _) => read.ignore_malformed = Some(flag(value)?),
            ("copy_to", Value::Array(names)) => {
                read.copy_to = names.iter().map(preview).collect();
            }
            ("copy_to", _) => read.copy_to = vec![preview(value)],
            _ => {
                return Err(IndexError::mapper_parsing(format!(
                    "unknown parameter [{param}] on mapper [{name}] of type [{kind}]"
                )));
            }
        }
    }
    type_named(kind)?;
    Ok(read)
}

fn properties(name: &str, value: &Value) -> Result<BTreeMap<String, String>, IndexError> {
    let shown = |of: &Value| format!("{}[{}]", java_class(of), preview(of));
    let Value::Object(given) = value else {
        return Err(IndexError::mapper_parsing(format!(
            "[properties] must be an object, got {} for field [{name}]",
            shown(value)
        )));
    };
    let mut read = BTreeMap::new();
    for (inner, kind) in given {
        let why = match kind {
            Value::String(kind) => {
                read.insert(inner.clone(), kind.clone());
                continue;
            }
            Value::Null => format!("[properties] values can't be null (field [{name}])"),
            _ => format!(
                "[properties] values can only be strings, but got {} for field [{name}]",
                shown(kind)
            ),
        };
        return Err(IndexError::mapper_parsing(why));
    }
    Ok(read)
}

/// The type `kind` of a derived field. An `object` has no fields here.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for one that no derived field can have.
pub fn type_named(kind: &str) -> Result<FieldType, IndexError> {
    Ok(match kind {
        "boolean" => FieldType::Boolean,
        "date" => FieldType::Date(None),
        "geo_point" => FieldType::GeoPoint,
        "ip" => FieldType::Ip,
        "keyword" => FieldType::Keyword,
        "text" => FieldType::Text(TextField::default()),
        "long" => FieldType::Long,
        "double" => FieldType::Double,
        "float" => FieldType::Float,
        "object" => FieldType::Object(Properties::new()),
        _ => return Err(no_type(kind)),
    })
}

/// The error for `kind`, a type that no derived field can have.
pub(super) fn no_type(kind: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "Type [{kind}] isn't supported in Derived field context."
    ))
}

/// Java's error for a value of the class `from` where one of `to` has to be.
#[must_use]
pub fn not_a(from: &str, to: &str) -> IndexError {
    IndexError::of(
        ErrorKind::ClassCastException,
        format!(
            "class {from} cannot be cast to class {to} ({from} and {to} are in module java.base of loader 'bootstrap')"
        ),
    )
}

fn java_name(value: &Value) -> String {
    let class = java_class(value);
    let package = match value {
        Value::Array(_) | Value::Object(_) => "java.util",
        _ => "java.lang",
    };
    format!("{package}.{class}")
}

/// `fields` as `GET` shows them.
#[must_use]
pub fn render(fields: &DerivedFields) -> Value {
    json!(fields)
}

/// Adds `added` to `fields`, whose names no field in `properties` has.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a name that a field of another type has.
pub(super) fn merge(
    fields: &mut DerivedFields,
    added: &DerivedFields,
    properties: &Properties,
) -> Result<(), IndexError> {
    for (name, field) in added {
        if let Some(mapped) = properties.get(name) {
            return Err(changed(name, mapped.main().name(), DERIVED));
        }
        fields.insert(name.clone(), field.clone());
    }
    Ok(())
}

/// Refuses those of `properties` whose names `fields` have.
///
/// # Errors
///
/// Those of [`merge`].
pub(super) fn check(fields: &DerivedFields, properties: &Properties) -> Result<(), IndexError> {
    let taken = properties
        .iter()
        .find(|(name, _)| fields.contains_key(*name));
    match taken {
        Some((name, field)) => Err(changed(name, DERIVED, field.main().name())),
        None => Ok(()),
    }
}

fn changed(name: &str, from: &str, to: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "mapper [{name}] cannot be changed from type [{from}] to [{to}]"
    ))
}

#[cfg(test)]
mod tests;
