//! `ubi` in the `ext` of a search (User Behavior Insights, ADR 0348): who searched for what, to keep it with what was found.
//! <https://docs.opensearch.org/3.10/search-plugins/ubi/index/>

use std::collections::BTreeMap;

use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node},
    suggest,
};

pub const NAME: &str = "ubi";

const FIELDS: [&str; 6] = [
    "query_id",
    "user_query",
    "client_id",
    "application",
    "object_id_field",
    "query_attributes",
];

/// What a search says about who sent it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Ubi {
    pub query_id: Option<String>,
    pub user_query: Option<String>,
    pub client_id: Option<String>,
    pub application: Option<String>,
    /// The field of the documents that says which object they are about.
    pub object_id_field: Option<String>,
    pub query_attributes: BTreeMap<String, String>,
}

/// Parses `{"query_id": "...", "user_query": "..."}`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for anything else.
pub fn parse(field: &Field) -> Result<Ubi, IndexError> {
    let Some(fields) = field.value.fields() else {
        let what = format!("Expected START_OBJECT but was: {}", field.value.token());
        return Err(IndexError::x_content(field.value.pos, NAME, &what, None));
    };
    let mut ubi = Ubi::default();
    for field in fields {
        let part = match field.name.as_str() {
            "query_id" => &mut ubi.query_id,
            "user_query" => &mut ubi.user_query,
            "client_id" => &mut ubi.client_id,
            "application" => &mut ubi.application,
            "object_id_field" => &mut ubi.object_id_field,
            "query_attributes" => {
                ubi.query_attributes = attributes(field)?;
                continue;
            }
            _ => return Err(suggest::unknown_among(NAME, field, &FIELDS)),
        };
        let Kind::String(text) = &field.value.kind else {
            return Err(unfit(field));
        };
        *part = Some(text.clone());
    }
    Ok(ubi)
}

fn unfit(field: &Field) -> IndexError {
    let (name, token) = (&field.name, field.value.token());
    let what = format!("{name} doesn't support values of type: {token}");
    IndexError::x_content(field.value.pos, NAME, &what, None)
}

fn attributes(field: &Field) -> Result<BTreeMap<String, String>, IndexError> {
    let fields = field.value.fields().ok_or_else(|| unfit(field))?;
    let mut attributes = BTreeMap::new();
    for attribute in fields {
        let value = text(&attribute.value).map_err(|cause| {
            let what = format!("failed to parse field [{}]", field.name);
            IndexError::x_content(attribute.value.pos, NAME, &what, Some(cause))
        })?;
        attributes.insert(attribute.name.clone(), value);
    }
    Ok(attributes)
}

/// `value` as text, unless it is an object, a list or nothing.
///
/// # Errors
///
/// OpenSearch's `illegal_state_exception` for those.
pub(super) fn text(value: &Node) -> Result<String, IndexError> {
    match value.kind {
        Kind::Null | Kind::Array(_) | Kind::Object(_) => Err(IndexError::of(
            ErrorKind::IllegalStateException,
            format!(
                "Can't get text on a {} at {}:{}",
                value.token(),
                value.pos.line,
                value.pos.col
            ),
        )),
        _ => Ok(value.as_text()),
    }
}

#[cfg(test)]
mod tests;
