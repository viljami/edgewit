//! The typed mapping model (ADR 0005, T-53): what the create body's `mappings` may hold, and how `GET /{index}`
//! shows it. <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::error::IndexError;

/// Fields by name. Sorted, as OpenSearch shows them.
pub type Properties = BTreeMap<String, FieldType>;

/// An index's mappings: `dynamic` and the fields, at the root only (ADR 0005).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mappings {
    pub dynamic: Dynamic,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: Properties,
}

/// What happens to a document field the mappings do not name. Spec §4's default is `strict`; T-54 adds `false`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dynamic {
    #[default]
    Strict,
}

impl Dynamic {
    /// The value as OpenSearch shows it: always a string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "strict",
        }
    }
}

/// A field's type. `Object` holds its own fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldType {
    Keyword,
    Long,
    Integer,
    Short,
    Byte,
    Double,
    Float,
    Boolean,
    Date,
    Object(Properties),
}

impl FieldType {
    /// The leaf types by their OpenSearch name; `object` is not a leaf.
    const LEAVES: [(&'static str, Self); 9] = [
        ("keyword", Self::Keyword),
        ("long", Self::Long),
        ("integer", Self::Integer),
        ("short", Self::Short),
        ("byte", Self::Byte),
        ("double", Self::Double),
        ("float", Self::Float),
        ("boolean", Self::Boolean),
        ("date", Self::Date),
    ];

    /// The type OpenSearch spells `name`; an object starts without fields.
    fn named(name: &str) -> Option<Self> {
        if name == "object" {
            return Some(Self::Object(Properties::new()));
        }
        Self::LEAVES
            .iter()
            .find_map(|(leaf, of)| (*leaf == name).then(|| of.clone()))
    }

    /// The type name as OpenSearch spells it.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Object(_) => "object",
            leaf => Self::LEAVES
                .iter()
                .find_map(|(name, of)| (of == leaf).then_some(*name))
                .unwrap_or_default(),
        }
    }
}

impl Mappings {
    /// Parses the create body's `mappings` value.
    ///
    /// # Errors
    ///
    /// `mapper_parsing_exception` with OpenSearch's message for what OpenSearch refuses, and for what Edgewit does not
    /// support yet (spec §4): any root key but `dynamic` and `properties`, a `dynamic` other than `strict`, an unknown
    /// type, or a field parameter other than `type` (and `properties` on an object).
    pub fn parse(value: &Value) -> Result<Self, IndexError> {
        let root = value.as_object().ok_or_else(|| {
            IndexError::mapper_parsing("Root mapping definition must be an object")
        })?;
        let mut mappings = Self::default();
        let mut unsupported = Vec::new();
        for (key, value) in root {
            match key.as_str() {
                "dynamic" => mappings.dynamic = parse_dynamic(value)?,
                "properties" => mappings.properties = parse_properties(value)?,
                _ => unsupported.push(format!("{key} : {value}")),
            }
        }
        if !unsupported.is_empty() {
            return Err(IndexError::mapper_parsing(format!(
                "Root mapping definition has unsupported parameters:  [{}]",
                unsupported.join("] [")
            )));
        }
        Ok(mappings)
    }

    /// The mappings as OpenSearch's `GET /{index}` shows them: `dynamic` as a string and always present, `properties`
    /// only when there are fields, and objects with fields without `"type":"object"`.
    #[must_use]
    pub fn render(&self) -> Value {
        let mut out = json!({ "dynamic": self.dynamic.as_str() });
        if !self.properties.is_empty() {
            out["properties"] = render_properties(&self.properties);
        }
        out
    }
}

/// `dynamic` as a string or JSON value: only `strict` is accepted until T-54.
fn parse_dynamic(value: &Value) -> Result<Dynamic, IndexError> {
    let text = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    if text == Dynamic::Strict.as_str() {
        Ok(Dynamic::Strict)
    } else {
        Err(IndexError::mapper_parsing(format!(
            "Edgewit supports [dynamic] [strict] only, got [{text}]"
        )))
    }
}

fn parse_properties(value: &Value) -> Result<Properties, IndexError> {
    let fields = value.as_object().ok_or_else(|| {
        IndexError::mapper_parsing(format!(
            "Expected map for property [properties] but got [{value}]"
        ))
    })?;
    fields
        .iter()
        .map(|(name, field)| Ok((name.clone(), parse_field(name, field)?)))
        .collect()
}

/// One field: its `type` (an object when only `properties` is given) and no other parameter.
fn parse_field(name: &str, value: &Value) -> Result<FieldType, IndexError> {
    let params = value.as_object().ok_or_else(|| {
        IndexError::mapper_parsing(format!(
            "Expected map for property [fields] on field [{name}] but got [{value}]"
        ))
    })?;
    let mut field = match params.get("type") {
        None if params.contains_key("properties") => FieldType::Object(Properties::new()),
        None => {
            return Err(IndexError::mapper_parsing(format!(
                "No type specified for field [{name}]"
            )));
        }
        Some(kind) => {
            let kind = kind
                .as_str()
                .map_or_else(|| kind.to_string(), str::to_owned);
            FieldType::named(&kind).ok_or_else(|| {
                IndexError::mapper_parsing(format!(
                    "No handler for type [{kind}] declared on field [{name}]"
                ))
            })?
        }
    };
    for (param, value) in params {
        match (param.as_str(), &mut field) {
            ("type", _) => {}
            ("properties", FieldType::Object(properties)) => *properties = parse_properties(value)?,
            _ => {
                return Err(IndexError::mapper_parsing(format!(
                    "unknown parameter [{param}] on mapper [{name}] of type [{}]",
                    field.name()
                )));
            }
        }
    }
    Ok(field)
}

fn render_properties(properties: &Properties) -> Value {
    let fields: Map<String, Value> = properties
        .iter()
        .map(|(name, field)| {
            let shown = match field {
                FieldType::Object(inner) if inner.is_empty() => json!({ "type": "object" }),
                FieldType::Object(inner) => json!({ "properties": render_properties(inner) }),
                leaf => json!({ "type": leaf.name() }),
            };
            (name.clone(), shown)
        })
        .collect();
    fields.into()
}

#[cfg(test)]
mod tests;
