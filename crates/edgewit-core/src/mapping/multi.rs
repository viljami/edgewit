//! Multi-fields (`fields`) of the types other than `text` (ADR 0204): a value indexed once more as other types, at
//! `{field}.{name}`. [`super::TextField`] keeps its own.
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/fields/>

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{FieldType, Options, Properties, given::java_class, parse_field, typing::Typed};
use crate::{analysis::params, error::IndexError, java_hash};

pub(super) const PARAM: &str = "fields";

static NONE: LazyLock<Properties> = LazyLock::new(Properties::new);

/// A field and its multi-fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MultiField {
    main: FieldType,
    fields: Properties,
}

impl FieldType {
    /// The field itself, without its multi-fields.
    #[must_use]
    pub fn main(&self) -> &Self {
        match self {
            Self::Multi(multi) => &multi.main,
            field => field,
        }
    }

    /// The multi-fields by name.
    #[must_use]
    pub fn fields(&self) -> &Properties {
        match self {
            Self::Multi(multi) => &multi.fields,
            Self::Text(text) => &text.fields,
            _ => &NONE,
        }
    }

    /// Whether it is a field that a `search_as_you_type` field has below it, which the mapping does not show.
    #[must_use]
    pub fn is_hidden(&self) -> bool {
        matches!(self, Self::Text(text) if text.typed.is_some_and(Typed::is_hidden))
    }

    /// The field itself, and its multi-fields unless it keeps them as `text` does.
    pub(super) fn parts_mut(&mut self) -> (&mut Self, Option<&mut Properties>) {
        match self {
            Self::Multi(multi) => (&mut multi.main, Some(&mut multi.fields)),
            field => (field, None),
        }
    }

    /// The field with `fields` in the place of its multi-fields.
    #[must_use]
    pub(crate) fn with_fields(self, fields: Properties) -> Self {
        match self {
            Self::Text(mut text) => {
                text.fields = fields;
                Self::Text(text)
            }
            Self::Multi(multi) => multi.main.with_fields(fields),
            main if fields.is_empty() => main,
            main => Self::Multi(Box::new(MultiField { main, fields })),
        }
    }
}

/// The `fields` object: leaf fields only, as OpenSearch refuses objects there.
pub(super) fn parse(
    value: &Value,
    path: &str,
    options: &mut Options,
) -> Result<Properties, IndexError> {
    let fields = match value {
        Value::Object(fields) => fields,
        Value::Array(items) if items.is_empty() => return Ok(Properties::new()),
        _ => {
            return Err(IndexError::mapper_parsing(format!(
                "expected map for property [fields] on field [{}] or [fields] but got a class java.{}.{}",
                java_hash::shown(value),
                if value.is_array() { "util" } else { "lang" },
                java_class(value)
            )));
        }
    };
    let mut properties = Properties::new();
    for (name, definition) in fields {
        if !definition.is_object() {
            return Err(IndexError::mapper_parsing(format!(
                "illegal field [{name}], only fields can be specified inside fields"
            )));
        }
        let Some(kind) = definition.get("type") else {
            return Err(IndexError::mapper_parsing(format!(
                "no type specified for property [{name}]"
            )));
        };
        let kind = params::text(kind);
        // OpenSearch takes a `flat_object`, and then refuses every value, as the field itself takes no object.
        if ["object", "nested", "alias", "flat_object"].contains(&kind.as_str()) {
            return Err(IndexError::mapper_parsing(format!(
                "Type [{kind}] cannot be used in multi field"
            )));
        }
        let field = parse_field(name, &format!("{path}.{name}"), definition, options);
        let field = field.map_err(|error| match error.reason.strip_prefix("No handler") {
            Some(rest) => IndexError::mapper_parsing(format!("no handler{rest}")),
            None => error,
        })?;
        properties.insert(name.clone(), field);
    }
    Ok(properties)
}

#[cfg(test)]
mod tests;
