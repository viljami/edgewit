//! The typed mapping model (ADR 0005, T-53): what the create body's `mappings` may hold, and how `GET /{index}`
//! shows it. <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>

use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    analysis::{params, registry::Analyzers},
    decimal::Factor,
    error::IndexError,
    java_hash,
    kept_order::Order,
    shared::SharedMap,
    similarity::Similarities,
};

pub use access::Unindexed;
pub use completion::{CompletionField, ContextField, ContextKind};
pub(crate) use constant::misfit;
use derived::DerivedFields;
pub use feature::is_feature;
use field::parse_field;
pub(crate) use given::java_class;
pub use join::Join;
pub use knn::{
    ENGINES, KnnField, Method, SearchedBy, data_type_named, has_direction, has_length, space_named,
};
pub use malformed::Skips;
pub use options::Options;
pub use relation::Relation;
use render::render_properties;
pub(super) use root::parse_dynamic;
pub use root::{Detection, Dynamic, Restricted};
pub use shape::ShapeField;
pub use templates::DynamicTemplate;
pub use text::{Seeks, TextField};
pub use unmapped::Unmapped;
pub(crate) use values::{exact, uncoerced};

/// OpenSearch's date format when a date field gives none; GET does not show it.
pub const DEFAULT_DATE_FORMAT: &str = "strict_date_optional_time||epoch_millis";

/// Fields by name. Sorted, as OpenSearch shows them.
pub type Properties = SharedMap<String, FieldType>;

/// An index's mappings: `dynamic` and the fields, at the root only (ADR 0005).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mappings {
    pub dynamic: Dynamic,
    /// Whether the index was given `dynamic`: OpenSearch shows it only then. A catalog from before 3.0 always gave it.
    #[serde(default = "given")]
    pub dynamic_set: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: Properties,
    /// The fields whose values a script gives ([`derived`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub derived: DerivedFields,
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
    /// What requests see of a document (ADR 0365).
    #[serde(default, skip_serializing_if = "source::Shown::is_whole")]
    pub source: source::Shown,
    /// Whether the index follows its fields' `index`, `doc_values` and `ignore_above` ([`access`], ADR 0112). One from
    /// a release that did not keeps every value searchable until it is reindexed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub follows_options: bool,
    /// What the index keeps of a `keyword` with `index: false`.
    #[serde(default)]
    pub unindexed: Unindexed,
    /// The analyzers of the index, which its settings define.
    #[serde(skip, default = "Analyzers::builtin")]
    pub analyzers: Arc<Analyzers>,
    /// The order in which the index keeps its documents, which its settings define.
    #[serde(skip)]
    pub order: Order,
    /// The similarities of the index, which its settings define.
    #[serde(skip)]
    pub similarities: Arc<Similarities>,
    /// What the index leaves out of a document instead of refusing it, which its settings keep.
    #[serde(skip)]
    pub skips: Skips,
    /// What searches its vectors, which its settings keep (`index.knn`).
    #[serde(skip)]
    pub knn: SearchedBy,
    /// What a saved query takes a field for that they do not have, which its settings keep.
    #[serde(skip)]
    pub unmapped: Unmapped,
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
    pub derived: DerivedFields,
    pub meta: Option<Value>,
    pub options: Options,
    pub detection: Detection,
    pub routing_required: Option<bool>,
    pub source: Option<source::Shown>,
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
                    join::settle(&mut update.properties, &mut update.options)?;
                }
                "derived" => update.derived = derived::parse(value)?,
                "_meta" if value.is_object() => update.meta = Some(value.clone()),
                "_source" => update.source = Some(source::Shown::parse(value)?),
                "_routing" => update.routing_required = Some(routing::parse(value)?),
                key if update.detection.set(key, value)? => {}
                _ => unsupported.push(format!("{key} : {}", java_hash::shown(value))),
            }
        }
        if !unsupported.is_empty() {
            return Err(IndexError::mapper_parsing(format!(
                "Root mapping definition has unsupported parameters:  [{}]",
                unsupported.join("] [")
            )));
        }
        derived::check(&update.derived, &update.properties)?;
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
        if let Some(source) = &self.source {
            source.render(&mut out);
        }
        self.detection.render(&mut out);
        out.insert(
            "properties".to_owned(),
            render_properties(&self.properties, "", &self.options),
        );
        if !self.derived.is_empty() {
            out.insert("derived".to_owned(), derived::render(&self.derived));
        }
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
    /// The sketch of many values, of this precision ([`hll`]).
    Hll(u32),
    /// An object of which each value is a `keyword` ([`flat`]).
    FlatObject,
    /// Points, lines and areas on the map ([`crate::geo::shape`]).
    GeoShape(ShapeField),
    /// A place on a flat map ([`crate::geo::shape::plane`]).
    XyPoint,
    /// Points, lines and areas on a flat map.
    XyShape(ShapeField),
    /// Ranges, whose ends are of this type ([`crate::ranges`]).
    Range(Box<FieldType>),
    /// A number that a `rank_feature` query scores by ([`crate::features`]).
    RankFeature,
    /// Such numbers by name.
    RankFeatures,
    /// Such numbers by the numbers of tokens ([`sparse`]).
    SparseVector,
    /// A saved query, that a `percolate` query matches a document against ([`crate::search::percolate`]).
    Percolator,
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
            derived: update.derived,
            meta: update.meta,
            options: update.options,
            detection: update.detection,
            routing_required: update.routing_required.unwrap_or(false),
            source: update.source.unwrap_or_default(),
            ..Self::default()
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
            self.source.render(root);
            self.detection.render(root);
        }
        if !self.derived.is_empty() {
            out["derived"] = derived::render(&self.derived);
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
    let fields = match value {
        Value::Object(fields) => fields,
        // As in OpenSearch, which reads what an empty PHP array becomes.
        Value::Array(items) if items.is_empty() => return Ok(Properties::new()),
        _ => return Err(IndexError::parse("properties must be a map type")),
    };
    let mut properties = Properties::new();
    for (name, field) in fields {
        if field.as_array().is_some_and(Vec::is_empty) {
            continue;
        }
        let name = field_name(name)?;
        let mut path = name.rsplit('.');
        let leaf = path.next().unwrap_or_default();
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

/// The name of a field without the dots at its end, which OpenSearch does not see.
fn field_name(name: &str) -> Result<&str, IndexError> {
    let seen = name.trim_end_matches('.');
    if seen.is_empty() && !name.is_empty() {
        return Err(IndexError::mapper_parsing(format!(
            "Invalid field name {name}"
        )));
    }
    if seen.split('.').any(str::is_empty) {
        return Err(IndexError::illegal_argument("name cannot be empty string"));
    }
    Ok(seen)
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

mod access;
pub(crate) mod alias;
pub(crate) mod binary;
pub mod by_field;
mod completion;
mod constant;
mod copies;
mod date;
pub mod derived;
mod dynamic;
mod feature;
mod field;
pub(crate) mod flat;
mod given;
mod hll;
mod join;
mod knn;
mod limits;
mod malformed;
mod match_only;
mod merge;
pub mod multi;
mod nesting;
mod normalizer;
mod options;
mod plane;
mod relation;
mod render;
mod root;
pub mod routing;
mod scaled;
pub mod semantic;
mod shape;
pub mod source;
mod sparse;
mod templates;
#[cfg(test)]
mod tests;
mod text;
mod token_count;
mod types;
pub mod typing;
mod unmapped;
mod values;
mod version;
mod wildcard;
pub mod words;
