//! `terms`, with its values in the query or in documents (ADR 0251). The server reads the documents before the search runs and
//! puts the values into the request, as [`super::shape_query::indexed`] says.
//! <https://docs.opensearch.org/3.10/query-dsl/term/terms/#terms-lookup>

use edgewit_painless::classes::base64;
use serde_json::Value;

use super::{
    in_bitmap::{Bytes, InBitmap},
    query::{self, Query, boost, object, unsupported},
    shape_query::indexed::{FOUND, REFUSED, refusal, unread},
};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node},
    suggest,
};

/// What OpenSearch's parser of the lookup calls itself.
const PARSER: &str = "terms_lookup";
/// The parameters of a lookup.
const PARAMS: [&str; 6] = ["index", "id", "path", "routing", "store", "query"];

/// Parses `terms`: a field with a list of values, or with where to look them up.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for a field without values and for a second one, those of [`Lookup::parse`], and the
/// error that reading the documents gave.
pub fn terms(body: &Node) -> Result<Query, IndexError> {
    let mut weight = 1.0;
    let mut is_bitmap = false;
    let mut found: Option<(String, Given)> = None;
    for field in object("terms", body)? {
        match (field.name.as_str(), &field.value.kind) {
            (name, Kind::Null) => {
                let why = format!("[terms] unknown token [VALUE_NULL] after [{name}]");
                return Err(IndexError::parsing(why, field.value.pos));
            }
            ("boost", _) => weight = boost("terms", &field.value)?,
            ("_name", _) => {}
            // A list or an object of this name is a field.
            ("value_type", kind) if !matches!(kind, Kind::Array(_) | Kind::Object(_)) => {
                is_bitmap = value_type(&field.value)?;
            }
            (_, Kind::Array(items)) => {
                if found.is_some() {
                    return Err(IndexError::parsing(
                        "[terms] query does not support multiple fields",
                        field.value.pos,
                    ));
                }
                listed(&field.name, &field.value, items)?;
                let values = items.iter().map(Node::to_value).collect();
                found = Some((field.name.clone(), Given::Here(values)));
            }
            (name, Kind::Object(params)) => {
                if let Some((first, _)) = found {
                    let why = format!(
                        "[terms] query does not support more than one field. Already got: [{first}] but also found [{name}]"
                    );
                    return Err(IndexError::parsing(why, field.pos));
                }
                let given = Given::LookedUp {
                    is_stored: Lookup::parse(params)?.is_stored,
                    values: looked_up(params)?,
                };
                found = Some((name.to_owned(), given));
            }
            _ => return Err(unsupported("terms", field)),
        }
    }
    let (field, given) = found.ok_or_else(|| {
        IndexError::parsing(
            "[terms] query requires a field name, followed by array of terms or a document lookup specification",
            body.end,
        )
    })?;
    if is_bitmap && let Some(bytes) = given.bitmap()? {
        let bytes = Bytes(bytes.into());
        return Ok(Query::InBitmap(InBitmap {
            field,
            bytes,
            boost: weight,
        }));
    }
    // A lookup that finds nothing matches nothing, whatever the field is.
    Ok(match given {
        Given::Here(values)
        | Given::LookedUp {
            values: Some(values),
            ..
        } => Query::Terms {
            field,
            values,
            boost: weight,
        },
        Given::LookedUp { values: None, .. } => Query::MatchNone,
    })
}

/// The values of a `terms` query.
enum Given {
    Here(Vec<Value>),
    /// `None` when the documents have none.
    LookedUp {
        is_stored: bool,
        values: Option<Vec<Value>>,
    },
}

impl Given {
    /// The bitmap that is the only value; `None` for the values of a lookup in the `_source`, which OpenSearch takes for texts.
    fn bitmap(&self) -> Result<Option<Vec<u8>>, IndexError> {
        let (values, why) = match self {
            Self::Here(values) => (
                values,
                "Invalid value for bitmap type: Expected a single-element array with a base64 encoded serialized bitmap.",
            ),
            Self::LookedUp {
                is_stored: true,
                values: Some(values),
            } => (
                values,
                "Invalid value for bitmap type: Expected a single base64 encoded serialized bitmap.",
            ),
            Self::LookedUp { .. } => return Ok(None),
        };
        let [Value::String(text)] = &values[..] else {
            return Err(IndexError::illegal_argument(why));
        };
        let bytes = base64::decoded(text, false).map_err(IndexError::illegal_argument)?;
        Ok(Some(bytes))
    }
}

/// Refuses `items`, the terms of `field` in `list`, when one is a `null` or a list. OpenSearch takes the end of a list among
/// them for the end of them all, and refuses what comes after it.
fn listed(field: &str, list: &Node, items: &[Node]) -> Result<(), IndexError> {
    for (item, at) in items.iter().zip(1..) {
        match &item.kind {
            Kind::Null => {
                let why = "No value specified for terms query";
                return Err(IndexError::parsing(why, item.pos));
            }
            Kind::Array(inner) => {
                listed(field, item, inner)?;
                let (next, pos) = items.get(at).map_or(("END_ARRAY", list.closes()), |next| {
                    (next.token(), next.pos)
                });
                let why = match next {
                    "END_ARRAY" | "VALUE_NULL" => {
                        format!("[terms] unknown token [{next}] after [{field}]")
                    }
                    "START_ARRAY" => "[terms] query does not support multiple fields".to_owned(),
                    _ => format!("[terms] query does not support [{field}]"),
                };
                return Err(IndexError::parsing(why, pos));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Whether the `value_type` in `node` says that the value is a bitmap.
fn value_type(node: &Node) -> Result<bool, IndexError> {
    let shown = super::compile::text(&node.to_value());
    if shown.eq_ignore_ascii_case("bitmap") {
        return Ok(true);
    }
    if shown.eq_ignore_ascii_case("default") {
        return Ok(false);
    }
    let why = format!("{shown} is not valid value_type");
    Err(IndexError::illegal_argument(why))
}

/// The values that the server put into the lookup `params`; `None` for none.
fn looked_up(params: &[Field]) -> Result<Option<Vec<Value>>, IndexError> {
    let named = |name: &str| params.iter().find(|param| param.name == name);
    if let Some(refused) = named(REFUSED) {
        return Err(refusal(&refused.value.to_value()));
    }
    match named(FOUND).map(|found| found.value.to_value()) {
        Some(Value::Array(values)) => Ok((!values.is_empty()).then_some(values)),
        _ => Err(unread("[terms] with values from a document")),
    }
}

/// Where the values of a `terms` query are.
#[derive(Debug, Clone, PartialEq)]
pub struct Lookup {
    pub index: String,
    pub path: String,
    pub routing: Option<String>,
    /// Whether the values are asked for as stored fields.
    pub is_stored: bool,
    pub of: Of,
}

/// Which documents have the values of a `terms` query.
#[derive(Debug, Clone, PartialEq)]
pub enum Of {
    Id(String),
    /// Those that match this query.
    Query(Value),
}

impl Lookup {
    /// The lookup that `params` ask for.
    ///
    /// # Errors
    ///
    /// OpenSearch's `x_content_parse_exception` for an unknown parameter, a value of another type and a query that cannot be
    /// read, and its `illegal_argument_exception` for a missing `index` or `path`.
    pub fn parse(params: &[Field]) -> Result<Self, IndexError> {
        let (mut index, mut path, mut routing) = (None, None, None);
        let (mut id, mut by_query) = (None, None);
        let mut is_stored = false;
        for param in params {
            match param.name.as_str() {
                "index" => index = Some(text(param)?),
                "path" => path = Some(text(param)?),
                "id" => id = Some(text(param)?),
                "routing" => routing = Some(text(param)?),
                // Edgewit keeps stored fields in the `_source` alone, where the values are read either way.
                "store" => is_stored = flag(param)?,
                "query" => {
                    if param.value.fields().is_none() {
                        return Err(wrong_type(param));
                    }
                    match query::parse(&param.value) {
                        // The search that finds the documents reads what this query names.
                        Err(why) if !why.is_of_read() => {
                            let what = "failed to parse field [query]";
                            let end = param.value.end;
                            return Err(IndexError::x_content(end, PARSER, what, Some(why)));
                        }
                        _ => {}
                    }
                    by_query = Some(param.value.to_value());
                }
                FOUND | REFUSED => {}
                _ => {
                    return Err(suggest::unknown_field(PARSER, param));
                }
            }
        }
        let (index, path) = match (index, path) {
            (Some(index), Some(path)) => (index, path),
            (index, path) => {
                let missing = match (index, path) {
                    (None, None) => "index, path",
                    (None, _) => "index",
                    _ => "path",
                };
                let why = format!("Required [{missing}]");
                return Err(IndexError::illegal_argument(why));
            }
        };
        let of = match (id, by_query) {
            (Some(id), None) => Of::Id(id),
            (None, Some(query)) => Of::Query(query),
            (id, _) => {
                let why = if id.is_some() {
                    "[terms] query lookup element cannot specify both id and query."
                } else {
                    "[terms] query lookup element requires specifying either the id or the query."
                };
                let what = "Failed to build [terms_lookup] after last required field arrived";
                let error = IndexError::of(ErrorKind::XContentParseException, what);
                return Err(error.with_caused_by(IndexError::illegal_argument(why)));
            }
        };
        Ok(Self {
            index,
            path,
            routing,
            is_stored,
            of,
        })
    }

    /// The lookup that the field `node` of a `terms` query is; `None` for the parameter of an aggregation and for one that
    /// [`terms`] refuses.
    #[must_use]
    pub fn of_field(node: &Node) -> Option<Self> {
        let params = node.fields()?;
        let is_one = !params.is_empty()
            && params
                .iter()
                .all(|param| PARAMS.contains(&param.name.as_str()));
        is_one.then(|| Self::parse(params).ok())?
    }
}

fn text(param: &Field) -> Result<String, IndexError> {
    let text = param.value.as_str().map(str::to_owned);
    text.ok_or_else(|| wrong_type(param))
}

fn flag(param: &Field) -> Result<bool, IndexError> {
    match (&param.value.kind, param.value.as_str()) {
        (Kind::Bool(flag), _) => Ok(*flag),
        (_, Some("true")) => Ok(true),
        (_, Some("false")) => Ok(false),
        (_, Some(text)) => {
            let why =
                format!("Failed to parse value [{text}] as only [true] or [false] are allowed.");
            let what = format!("failed to parse field [{}]", param.name);
            let why = Some(IndexError::illegal_argument(why));
            Err(IndexError::x_content(param.value.pos, PARSER, &what, why))
        }
        _ => Err(wrong_type(param)),
    }
}

fn wrong_type(param: &Field) -> IndexError {
    let (name, token) = (&param.name, param.value.token());
    let what = format!("{name} doesn't support values of type: {token}");
    IndexError::x_content(param.value.pos, PARSER, &what, None)
}

#[cfg(test)]
mod tests;
