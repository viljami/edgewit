//! The typed mapping model (ADR 0005, T-53): what the create body's `mappings` may hold, and how `GET /{index}`
//! shows it. <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    date_format::{self, FormatError},
    error::IndexError,
};

pub use options::Options;
pub use text::TextField;

/// OpenSearch 3.10's field types that Edgewit does not support.
/// <https://docs.opensearch.org/3.10/field-types/supported-field-types/index/>
const UNSUPPORTED_OPENSEARCH_TYPES: &[&str] = &[
    "alias",
    "binary",
    "completion",
    "constant_keyword",
    "date_nanos",
    "date_range",
    "derived",
    "double_range",
    "flat_object",
    "float_range",
    "geo_point",
    "geo_shape",
    "half_float",
    "integer_range",
    "ip",
    "ip_range",
    "join",
    "knn_vector",
    "long_range",
    "match_only_text",
    "percolator",
    "rank_feature",
    "rank_features",
    "scaled_float",
    "search_as_you_type",
    "semantic",
    "sparse_vector",
    "star_tree",
    "token_count",
    "unsigned_long",
    "wildcard",
    "xy_point",
    "xy_shape",
];

/// OpenSearch's date format when a date field gives none; GET does not show it.
pub const DEFAULT_DATE_FORMAT: &str = "strict_date_optional_time||epoch_millis";

/// Fields by name. Sorted, as OpenSearch shows them.
pub type Properties = BTreeMap<String, FieldType>;

/// An index's mappings: `dynamic` and the fields, at the root only (ADR 0005).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mappings {
    pub dynamic: Dynamic,
    /// Whether the index was given `dynamic`: OpenSearch shows it only then. A catalog from before 3.0 always gave it.
    #[serde(default = "given")]
    pub dynamic_set: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: Properties,
    /// The root's `_meta`, kept as given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
    /// The parameters that change no type, by field path ([`options`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: Options,
}

impl Default for Mappings {
    /// No fields, and OpenSearch's default `dynamic` without having been given it.
    fn default() -> Self {
        Self {
            dynamic: Dynamic::default(),
            dynamic_set: false,
            properties: Properties::new(),
            meta: None,
            options: Options::new(),
        }
    }
}

fn given() -> bool {
    true
}

/// A mapping body as `PUT /{index}/_mapping` reads it: like a create body's `mappings`, but an absent `dynamic`
/// leaves the index's own unchanged. Applied with [`Mappings::merge`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MappingUpdate {
    pub dynamic: Option<Dynamic>,
    pub properties: Properties,
    pub meta: Option<Value>,
    pub options: Options,
}

impl MappingUpdate {
    /// Parses a `PUT /{index}/_mapping` request body.
    ///
    /// # Errors
    ///
    /// `parse_exception` for an empty body or invalid JSON, then those of [`MappingUpdate::parse`].
    pub fn from_body(body: &[u8]) -> Result<Self, IndexError> {
        if body.iter().all(u8::is_ascii_whitespace) {
            return Err(IndexError::parse("request body is required"));
        }
        let value: Value = serde_json::from_slice(body)
            .map_err(|err| IndexError::parse(format!("Failed to parse content to map: {err}")))?;
        Self::parse(&value)
    }

    /// Parses a mapping body with the create-index rules.
    ///
    /// # Errors
    ///
    /// `mapper_parsing_exception`: with OpenSearch's message for a root key other than `dynamic` and `properties`, an
    /// unknown type or a field parameter other than `type` (and `properties` on an object); with Edgewit's message
    /// (spec §4) for an OpenSearch type Edgewit does not support.
    pub fn parse(value: &Value) -> Result<Self, IndexError> {
        let root = value.as_object().ok_or_else(|| {
            IndexError::mapper_parsing("Root mapping definition must be an object")
        })?;
        let mut update = Self::default();
        let mut unsupported = Vec::new();
        for (key, value) in root {
            match key.as_str() {
                "dynamic" => update.dynamic = Some(parse_dynamic(value)?),
                "properties" => {
                    update.properties = parse_properties(value, "", &mut update.options)?;
                }
                "_meta" if value.is_object() => update.meta = Some(value.clone()),
                _ => unsupported.push(format!("{key} : {value}")),
            }
        }
        if !unsupported.is_empty() {
            return Err(IndexError::mapper_parsing(format!(
                "Root mapping definition has unsupported parameters:  [{}]",
                unsupported.join("] [")
            )));
        }
        Ok(update)
    }

    /// The update as a `PUT /{index}/_mapping` body.
    #[must_use]
    pub fn render(&self) -> Value {
        let mut out = Map::new();
        if let Some(dynamic) = self.dynamic {
            out.insert("dynamic".to_owned(), dynamic.as_str().into());
        }
        if let Some(meta) = &self.meta {
            out.insert("_meta".to_owned(), meta.clone());
        }
        out.insert(
            "properties".to_owned(),
            render_properties(&self.properties, "", &self.options),
        );
        out.into()
    }
}

/// What happens to a document field the mappings do not name (spec §4). `true` is the default, as in OpenSearch
/// (ADR 0038).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dynamic {
    /// A document with an unmapped field is rejected.
    Strict,
    /// Unmapped fields are kept in `_source` but not indexed.
    False,
    /// Unmapped fields are added to the mappings with an inferred type, then indexed (ADR 0026).
    #[default]
    True,
}

impl Dynamic {
    /// The value as OpenSearch shows it: always a string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::False => "false",
            Self::True => "true",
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
    /// The `format`, or `None` for OpenSearch's default [`DEFAULT_DATE_FORMAT`].
    Date(Option<String>),
    /// An IPv4 or IPv6 address ([`crate::ip`]).
    Ip,
    /// A latitude and longitude ([`crate::geo`]).
    GeoPoint,
    Text(TextField),
    Object(Properties),
}

impl FieldType {
    /// The type OpenSearch spells `name`; a date starts with the default format, an object without fields.
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "keyword" => Self::Keyword,
            "long" => Self::Long,
            "integer" => Self::Integer,
            "short" => Self::Short,
            "byte" => Self::Byte,
            "double" => Self::Double,
            "float" => Self::Float,
            "boolean" => Self::Boolean,
            "date" => Self::Date(None),
            "ip" => Self::Ip,
            "geo_point" => Self::GeoPoint,
            "text" => Self::Text(TextField::default()),
            "object" => Self::Object(Properties::new()),
            _ => return None,
        })
    }

    /// The type name as OpenSearch spells it.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Keyword => "keyword",
            Self::Long => "long",
            Self::Integer => "integer",
            Self::Short => "short",
            Self::Byte => "byte",
            Self::Double => "double",
            Self::Float => "float",
            Self::Boolean => "boolean",
            Self::Date(_) => "date",
            Self::Ip => "ip",
            Self::GeoPoint => "geo_point",
            Self::Text(_) => "text",
            Self::Object(_) => "object",
        }
    }
}

impl Mappings {
    /// Parses the create body's `mappings` value; an absent `dynamic` is OpenSearch's default, `true`.
    ///
    /// # Errors
    ///
    /// Those of [`MappingUpdate::parse`].
    pub fn parse(value: &Value) -> Result<Self, IndexError> {
        let update = MappingUpdate::parse(value)?;
        Ok(Self {
            dynamic: update.dynamic.unwrap_or_default(),
            dynamic_set: update.dynamic.is_some(),
            properties: update.properties,
            meta: update.meta,
            options: update.options,
        })
    }

    /// The mappings as OpenSearch's `GET /{index}` shows them: `dynamic` as a string when it was given, `properties`
    /// only when there are fields, and objects with fields without `"type":"object"`.
    #[must_use]
    pub fn render(&self) -> Value {
        let mut out = json!({});
        if self.dynamic_set {
            out["dynamic"] = json!(self.dynamic.as_str());
        }
        if let Some(meta) = &self.meta {
            out["_meta"] = meta.clone();
        }
        if !self.properties.is_empty() {
            out["properties"] = render_properties(&self.properties, "", &self.options);
        }
        out
    }
}

/// `dynamic` as a string or a JSON boolean: `strict`, `false` or `true`.
pub(super) fn parse_dynamic(value: &Value) -> Result<Dynamic, IndexError> {
    let text = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    match text.as_str() {
        "strict" => Ok(Dynamic::Strict),
        "false" => Ok(Dynamic::False),
        "true" => Ok(Dynamic::True),
        _ => Err(IndexError::mapper_parsing(format!(
            "Edgewit supports [dynamic] [strict], [false] or [true], got [{text}]"
        ))),
    }
}

/// The fields of a `properties` object. A dotted name (`a.b`) is an object `a` holding `b`, as in OpenSearch, and
/// merges with the other spellings of `a`.
fn parse_properties(
    value: &Value,
    prefix: &str,
    options: &mut Options,
) -> Result<Properties, IndexError> {
    let fields = value.as_object().ok_or_else(|| {
        IndexError::mapper_parsing(format!(
            "Expected map for property [properties] but got [{value}]"
        ))
    })?;
    let mut properties = Properties::new();
    for (name, field) in fields {
        let mut path = name.rsplit('.');
        let leaf = path.next().unwrap_or_default();
        if leaf.is_empty() || name.starts_with('.') || name.contains("..") {
            return Err(IndexError::mapper_parsing(format!(
                "field name [{name}] cannot contain an empty segment"
            )));
        }
        let mut field = parse_field(leaf, &format!("{prefix}{name}"), field, options)?;
        let mut field_name = leaf;
        for parent in path {
            field = FieldType::Object(Properties::from([(field_name.to_owned(), field)]));
            field_name = parent;
        }
        insert_field(&mut properties, field_name, field)?;
    }
    Ok(properties)
}

/// Adds `field` under `name`, merging two objects field by field. A field defined twice with different types is
/// refused, so no spelling silently wins.
fn insert_field(
    properties: &mut Properties,
    name: &str,
    field: FieldType,
) -> Result<(), IndexError> {
    let Some(existing) = properties.get_mut(name) else {
        properties.insert(name.to_owned(), field);
        return Ok(());
    };
    match (existing, field) {
        (FieldType::Object(existing), FieldType::Object(added)) => {
            for (inner, field) in added {
                insert_field(existing, &inner, field)?;
            }
            Ok(())
        }
        (existing, added) if *existing == added => Ok(()),
        (existing, added) => Err(IndexError::mapper_parsing(format!(
            "mapper [{name}] cannot be changed from type [{}] to [{}]",
            existing.name(),
            added.name()
        ))),
    }
}

/// One field at `path`: its `type` (an object when only `properties` is given) and the parameters its type has.
fn parse_field(
    name: &str,
    path: &str,
    value: &Value,
    options: &mut Options,
) -> Result<FieldType, IndexError> {
    let params = value.as_object().ok_or_else(|| {
        IndexError::mapper_parsing(format!(
            "Expected map for property [fields] on field [{name}] but got [{value}]"
        ))
    })?;
    let mut field = match params.get("type") {
        None if params.contains_key("properties")
            || params.contains_key("dynamic")
            || params.contains_key("enabled") =>
        {
            FieldType::Object(Properties::new())
        }
        None => {
            return Err(IndexError::mapper_parsing(format!(
                "No type specified for field [{name}]"
            )));
        }
        Some(kind) => {
            let kind = kind
                .as_str()
                .map_or_else(|| kind.to_string(), str::to_owned);
            if kind == options::NESTED {
                options::mark_nested(options, path);
                FieldType::Object(Properties::new())
            } else {
                FieldType::named(&kind).ok_or_else(|| unsupported_type(&kind, name))?
            }
        }
    };
    for (param, value) in params {
        let known = match (param.as_str(), &mut field) {
            ("type", _) => true,
            ("properties", FieldType::Object(properties)) => {
                *properties = parse_properties(value, &format!("{path}."), options)?;
                true
            }
            (_, FieldType::Object(_)) => options::object_param(options, path, param, value)?,
            ("format", FieldType::Date(format)) => {
                *format = parse_date_format(name, value)?;
                true
            }
            (_, FieldType::Text(text)) => {
                text.set(param, value, path, options)?
                    || options::leaf_param(options, path, param, value)?
            }
            _ => options::leaf_param(options, path, param, value)?,
        };
        if !known {
            return Err(IndexError::mapper_parsing(format!(
                "unknown parameter [{param}] on mapper [{name}] of type [{}]",
                field.name()
            )));
        }
    }
    Ok(field)
}

/// A date `format`: built-in names and Java patterns joined with `||` ([`date_format::check`]). The default is
/// stored as `None`, so GET leaves it out.
fn parse_date_format(field: &str, value: &Value) -> Result<Option<String>, IndexError> {
    let format = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    date_format::check(&format).map_err(|error| match error {
        FormatError::Invalid(reason) => IndexError::illegal_argument(format!(
            "Error parsing [format] on field [{field}]: {reason}"
        )),
        FormatError::Unsupported => IndexError::mapper_parsing(format!(
            "date format [{format}] on field [{field}] is not supported by Edgewit"
        )),
    })?;
    Ok((format != DEFAULT_DATE_FORMAT).then_some(format))
}

/// The error for a type Edgewit does not map: its own message for an OpenSearch type it does not support (spec §4),
/// OpenSearch's for a type that does not exist.
fn unsupported_type(kind: &str, field: &str) -> IndexError {
    let reason = if UNSUPPORTED_OPENSEARCH_TYPES.contains(&kind) {
        format!("type [{kind}] on field [{field}] is not supported by Edgewit")
    } else {
        format!("No handler for type [{kind}] declared on field [{field}]")
    };
    IndexError::mapper_parsing(reason)
}

/// `properties` as `GET` shows them, each field with its parameters from `options`; `prefix` is their parent's path
/// and a dot, or empty at the root.
fn render_properties(properties: &Properties, prefix: &str, options: &Options) -> Value {
    let fields: Map<String, Value> = properties
        .iter()
        .map(|(name, field)| {
            let path = format!("{prefix}{name}");
            let given = options.get(&path);
            let mut shown = match field {
                FieldType::Object(inner) if inner.is_empty() => json!({ "type": "object" }),
                FieldType::Object(inner) => {
                    json!({ "properties": render_properties(inner, &format!("{path}."), options) })
                }
                FieldType::Date(Some(format)) => json!({ "type": "date", "format": format }),
                FieldType::Text(text) => text.render(&|fields: &Properties| {
                    render_properties(fields, &format!("{path}."), options)
                }),
                leaf => json!({ "type": leaf.name() }),
            };
            if let (Some(given), Value::Object(shown)) = (given, &mut shown) {
                for (param, value) in given {
                    shown.insert(param.clone(), value.clone());
                }
            }
            (name.clone(), shown)
        })
        .collect();
    fields.into()
}

mod dynamic;
mod merge;
mod options;
#[cfg(test)]
mod tests;
mod text;
