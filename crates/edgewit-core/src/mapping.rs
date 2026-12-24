//! The typed mapping model (ADR 0005, T-53): what the create body's `mappings` may hold, and how `GET /{index}`
//! shows it. <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>

use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    analysis::{params, registry::Analyzers},
    decimal::Factor,
    error::IndexError,
};

pub use completion::{CompletionField, ContextField, ContextKind};
pub use knn::{KnnField, SearchedBy, has_direction, has_length};
pub use malformed::Skips;
pub use options::Options;
use render::render_properties;
pub(super) use root::parse_dynamic;
pub use root::{Detection, Dynamic, Restricted};
pub use shape::ShapeField;
pub use templates::DynamicTemplate;
pub use text::{Seeks, TextField};
pub(crate) use values::uncoerced;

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
    /// How `dynamic: true` types a new string ([`Detection`]).
    #[serde(default, skip_serializing_if = "Detection::is_default")]
    pub detection: Detection,
    /// `_routing.required` ([`routing`], ADR 0097).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub routing_required: bool,
    /// Whether the index follows its fields' `index`, `doc_values` and `ignore_above` ([`access`], ADR 0112). One from
    /// a release that did not keeps every value searchable until it is reindexed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub follows_options: bool,
    /// The analyzers of the index, which its settings define.
    #[serde(skip, default = "Analyzers::builtin")]
    pub analyzers: Arc<Analyzers>,
    /// What the index leaves out of a document instead of refusing it, which its settings keep.
    #[serde(skip)]
    pub skips: Skips,
    /// What searches its vectors, which its settings keep (`index.knn`).
    #[serde(skip)]
    pub knn: SearchedBy,
    /// What a search of a restricted user leaves out of them. Never stored.
    #[serde(skip)]
    pub restricted: Option<Restricted>,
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
    pub detection: Detection,
    pub routing_required: Option<bool>,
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
                    root::check(&update.properties)?;
                }
                "_meta" if value.is_object() => update.meta = Some(value.clone()),
                "_routing" => update.routing_required = Some(routing::parse(value)?),
                key if update.detection.set(key, value)? => {}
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
        routing::render(self.routing_required == Some(true), &mut out);
        self.detection.render(&mut out);
        out.insert(
            "properties".to_owned(),
            render_properties(&self.properties, "", &self.options),
        );
        out.into()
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
    UnsignedLong,
    HalfFloat,
    /// Its `scaling_factor`.
    ScaledFloat(Factor),
    Boolean,
    /// The `format`, or `None` for OpenSearch's default [`DEFAULT_DATE_FORMAT`].
    Date(Option<String>),
    /// The same, to the nanosecond ([`crate::moment`]).
    DateNanos(Option<String>),
    /// An IPv4 or IPv6 address ([`crate::ip`]).
    Ip,
    /// A latitude and longitude ([`crate::geo`]).
    GeoPoint,
    Text(TextField),
    Object(Properties),
    /// Texts to complete ([`crate::completion`]).
    Completion(CompletionField),
    /// Vectors to search by nearness ([`crate::vector`]).
    Knn(Box<KnnField>),
    /// Another name for the field at this path ([`alias`]).
    Alias(String),
    /// Base64 text ([`binary`]), and whether it is checked and indexed.
    Binary(bool),
    /// An object of which each value is a `keyword` ([`flat`]).
    FlatObject,
    /// Points, lines and areas on the map ([`crate::geo::shape`]).
    GeoShape(ShapeField),
    /// One of the others but `text` and objects, with multi-fields ([`multi`]).
    Multi(Box<multi::MultiField>),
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
            detection: update.detection,
            routing_required: update.routing_required.unwrap_or(false),
            follows_options: true,
            analyzers: Analyzers::builtin(),
            skips: Skips::default(),
            knn: SearchedBy::default(),
            restricted: None,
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
        if let Some(root) = out.as_object_mut() {
            routing::render(self.routing_required, root);
            self.detection.render(root);
        }
        if !self.properties.is_empty() {
            out["properties"] = render_properties(&self.properties, "", &self.options);
        }
        out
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

/// The type that `params` give the field at `path`, without its other parameters.
fn field_type(
    name: &str,
    path: &str,
    params: &Map<String, Value>,
    options: &mut Options,
) -> Result<FieldType, IndexError> {
    Ok(match params.get("type") {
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
            } else if kind == wildcard::WILDCARD {
                wildcard::mark(options, path);
                FieldType::Keyword
            } else {
                FieldType::named(&kind).ok_or_else(|| types::unsupported(&kind, name))?
            }
        }
    })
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
    if let Some(kind) = params.get("type")
        && params::text(kind) == alias::ALIAS
    {
        return alias::parse(name, params);
    }
    let mut field = field_type(name, path, params, options)?;
    if let FieldType::FlatObject = field {
        flat::read(options, path, name, params)?;
        return Ok(field);
    }
    let mut fields = Properties::new();
    for (param, value) in params {
        let known = match (param.as_str(), &mut field) {
            (multi::PARAM, field)
                if !matches!(field, FieldType::Object(_) | FieldType::Text(_)) =>
            {
                fields = multi::parse(value, path, options)?;
                true
            }
            (param, field) => set_param(field, (name, path), param, value, options)?,
        };
        if !known && matches!(field, FieldType::Object(_)) {
            return Err(options::unsupported(
                name,
                params,
                &["type", "properties", "dynamic", "enabled"],
            ));
        }
        if !known {
            if let FieldType::GeoPoint = field {
                let given = Map::from_iter([(param.clone(), value.clone())]);
                return Err(options::unsupported(name, &given, &[]));
            }
            let kind = wildcard::name_of(options, path, &field);
            return Err(options::unknown(param, name, kind));
        }
    }
    if let FieldType::Knn(field) = &field {
        field.check(name)?;
    }
    if matches!(field, FieldType::ScaledFloat(_)) && !params.contains_key("scaling_factor") {
        return Err(IndexError::illegal_argument(
            "Field [scaling_factor] is required",
        ));
    }
    if let FieldType::Binary(kept) = &mut field {
        *kept = binary::settle(options, path);
    }
    date::settle(&mut field, path, options);
    if fields.is_empty() {
        text::checked(field, path, options)
    } else {
        Ok(field.with_fields(fields))
    }
}

/// Sets the parameter `param` of the `field` with this name and path; `false` when its type does not have it.
fn set_param(
    field: &mut FieldType,
    (name, path): (&str, &str),
    param: &str,
    value: &Value,
    options: &mut Options,
) -> Result<bool, IndexError> {
    Ok(match (param, &mut *field) {
        ("type", _) => true,
        (_, field)
            if !matches!(field, FieldType::Object(_))
                && given::set(options, path, (name, field), param, value)? =>
        {
            true
        }
        ("properties", FieldType::Object(properties)) => {
            *properties = parse_properties(value, &format!("{path}."), options)?;
            true
        }
        (_, FieldType::Object(_)) => options::object_param(options, path, param, value)?,
        ("scaling_factor", FieldType::ScaledFloat(factor)) => {
            *factor = scaled::factor(name, value)?;
            true
        }
        ("format", FieldType::Date(format) | FieldType::DateNanos(format)) => {
            *format = date::format(name, value)?;
            true
        }
        ("print_format", FieldType::Date(_) | FieldType::DateNanos(_)) => {
            options::print_format(options, path, name, value)?
        }
        ("locale", FieldType::Date(_) | FieldType::DateNanos(_)) => {
            date::locale(options, path, value)?
        }
        (_, FieldType::Text(text)) => {
            text.set(param, value, path, options)?
                || options::leaf_param(options, path, param, value)?
        }
        (_, FieldType::Binary(_)) => binary::set(options, path, param, value)?,
        (_, FieldType::Completion(field)) => field.set(param, value, path)?,
        (_, FieldType::GeoShape(field)) => field
            .set(options, (name, path), param, value)
            .map(|()| true)?,
        (_, FieldType::Keyword) if wildcard::is_marked(options, path) => {
            wildcard::set(options, path, name, param, value)?
        }
        (_, FieldType::Knn(field)) => field.set((param, value), name, (options, path))?,
        (_, FieldType::Keyword) => {
            normalizer::set(options, path, name, param, value)?
                || options::leaf_param(options, path, param, value)?
        }
        _ => {
            malformed::set(options, path, (name, field), param, value)?
                || options::leaf_param(options, path, param, value)?
        }
    })
}

mod access;
pub(crate) mod alias;
pub(crate) mod binary;
pub mod by_field;
mod completion;
mod copies;
mod date;
mod dynamic;
pub(crate) mod flat;
mod given;
mod knn;
mod limits;
mod malformed;
mod match_only;
mod merge;
pub mod multi;
mod normalizer;
mod options;
mod render;
mod root;
pub mod routing;
mod scaled;
mod shape;
mod templates;
#[cfg(test)]
mod tests;
mod text;
mod types;
mod values;
mod wildcard;
pub mod words;
