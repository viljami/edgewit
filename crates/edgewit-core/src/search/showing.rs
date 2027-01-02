//! `_showing`, a query of Edgewit's own: the documents that show a user some text as a value of a `keyword` field. It
//! finds those of a bucket or of a `collapse` group whose key is a mask ([`crate::restrict::mask`]), which no document has.

use serde_json::{Value, json};
use tantivy::query::EmptyQuery;

use super::{
    column::cover::Showing as Masked,
    compile::{self, Compiled, Context, constant},
    query::Query,
};
use crate::{error::IndexError, fields, json_tree::Node, mapping::FieldType, restrict};

/// How a request between nodes names it.
pub const NAME: &str = "_showing";

/// Documents that show `value` at `field`.
#[derive(Debug, Clone, PartialEq)]
pub struct Showing {
    pub field: String,
    pub value: String,
}

/// The documents whose `field` is `value`, a key that a user who sees fields through `masks` was shown.
#[must_use]
pub fn dsl(masks: &[restrict::Masked], field: &str, value: &Value) -> Value {
    match value {
        Value::String(value) if masks.iter().any(|masks| masks.0.masks(field)) => {
            json!({NAME: {"field": field, "value": value}})
        }
        _ => json!({"term": {field: {"value": value}}}),
    }
}

/// Parses it.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown query when it is not as [`dsl`] writes it.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let given = body.to_value();
    let (Some(field), Some(value)) = (given["field"].as_str(), given["value"].as_str()) else {
        let why = format!("unknown query [{NAME}]");
        return Err(IndexError::parsing(why, body.pos));
    };
    Ok(Query::Showing(Showing {
        field: field.to_owned(),
        value: value.to_owned(),
    }))
}

impl Showing {
    /// The same as a `term`, for an index that does not mask the field.
    #[must_use]
    pub fn term(&self) -> Query {
        Query::Term {
            field: self.field.clone(),
            value: self.value.clone().into(),
            boost: 1.0,
        }
    }

    /// # Errors
    ///
    /// Those of a `term`.
    pub(super) fn on(&self, ctx: &Context<'_>) -> Result<Compiled, IndexError> {
        let masks = ctx.names.meta.masked_fields.as_ref();
        let mappings = ctx.mappings.shown();
        let path = mappings.target(&self.field);
        let Some(masks) = masks.filter(|masks| masks.0.masks(&path)) else {
            return compile::compile(&self.term(), ctx);
        };
        if !matches!(fields::lookup(mappings, &path), Some(FieldType::Keyword)) {
            return Ok(Box::new(EmptyQuery));
        }
        let query = Masked {
            path: path.into_owned(),
            text: self.value.clone(),
            masks: masks.clone(),
        };
        Ok(constant(Box::new(query), 1.0))
    }
}

#[cfg(test)]
mod tests;
