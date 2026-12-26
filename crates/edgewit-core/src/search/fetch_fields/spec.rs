//! Reads the lists `fields` and `docvalue_fields`, with the errors of OpenSearch.

use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node, Pos},
    search::{params, request::unknown_key},
    suggest,
};

/// The name of OpenSearch's parser for an item of either list.
const PARSER: &str = "docvalues_field";

/// One requested field or pattern, and the format its dates show in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldSpec {
    pub field: String,
    pub format: Option<String>,
}

/// Parses `fields` or `docvalue_fields`: an array of names or patterns, or of `{"field", "format"}` objects.
///
/// OpenSearch reads an object from the token after a `null` or the start of a list, and so does this.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for any other shape, its `x_content_parse_exception` for what an object does not have,
/// and its `illegal_argument_exception` for one without a `field`.
pub fn parse(field: &Field) -> Result<Vec<FieldSpec>, IndexError> {
    let Kind::Array(items) = &field.value.kind else {
        return Err(unknown_key(field));
    };
    let mut specs = Vec::new();
    let mut items = items.iter();
    while let Some(item) = items.next() {
        specs.push(match &item.kind {
            Kind::Object(parts) => object(parts, item.end)?,
            Kind::Null => first(items.next(), field.value.end)?,
            Kind::Array(inner) => {
                first(inner.first(), item.end)?;
                let (token, pos) = items
                    .next()
                    .map_or(("END_ARRAY", field.value.end), |next| {
                        (next.token(), next.pos)
                    });
                let why = format!("Unknown key for a {token} in [{}].", field.name);
                return Err(IndexError::parsing(why, pos));
            }
            _ => named(item),
        });
    }
    Ok(specs)
}

/// `field` of `inner_hits`, where one object stands for a list of it, as a list that [`parse`] reads.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for `inner_hits`, with what is wrong with an item under it.
pub fn of_object(field: &Field) -> Result<Field, IndexError> {
    const HOLDER: &str = "inner_hits";
    let items = match &field.value.kind {
        Kind::Array(items) => items.clone(),
        Kind::Object(_) => vec![field.value.clone()],
        _ => {
            let refused = params::refused(HOLDER, field);
            return Err(refused.read_at(field.value.pos));
        }
    };
    let list = |items: Vec<Node>| Field {
        value: Node {
            kind: Kind::Array(items),
            ..field.value.clone()
        },
        ..field.clone()
    };
    let is_list = |item: &&Node| matches!(item.kind, Kind::Array(_));
    let read = match items.iter().find(is_list) {
        Some(item) => {
            let why = "expected value but got [START_ARRAY]";
            Err(IndexError::of(ErrorKind::IllegalStateException, why).read_at(item.pos))
        }
        None => parse(&list(items.clone())),
    };
    match read {
        Ok(_) => Ok(list(items)),
        Err(error) => {
            let pos = error.place().unwrap_or(field.value.pos);
            let what = format!("failed to parse field [{}]", field.name);
            Err(IndexError::x_content(pos, HOLDER, &what, Some(error)).read_at(pos))
        }
    }
}

/// The object that is to come next, before the list ends at `end`.
fn first(next: Option<&Node>, end: Pos) -> Result<FieldSpec, IndexError> {
    let (token, pos) = match next {
        Some(Node {
            kind: Kind::Object(parts),
            end,
            ..
        }) => return object(parts, *end),
        Some(other) => (other.token(), other.pos),
        None => ("END_ARRAY", end),
    };
    let what = format!("Expected START_OBJECT but was: {token}");
    Err(IndexError::x_content(pos, PARSER, &what, None).read_at(pos))
}

/// The field that a text names. OpenSearch takes a number and a boolean for their text.
fn named(item: &Node) -> FieldSpec {
    FieldSpec {
        field: item.as_text(),
        format: None,
    }
}

/// The field of an object with `parts` that closes at `end`.
fn object(parts: &[Field], end: Pos) -> Result<FieldSpec, IndexError> {
    let (mut field, mut format) = (None, None);
    for part in parts {
        match (part.name.as_str(), &part.value.kind) {
            ("field", Kind::String(name)) => field = Some(name.clone()),
            ("format", Kind::Null) => format = None,
            ("format", Kind::String(given)) => {
                format = Some(given.clone()).filter(|given| given != "use_field_mapping");
            }
            ("field" | "format", _) => {
                return Err(params::refused(PARSER, part).read_at(part.value.pos));
            }
            // Clients of Elasticsearch send it. No answer of Edgewit names an unmapped field.
            ("include_unmapped", kind) if !matches!(kind, Kind::String(_)) => {}
            _ => return Err(suggest::unknown_field(PARSER, part).read_at(part.value.pos)),
        }
    }
    let field = params::required(field, "field").map_err(|error| error.read_at(end))?;
    Ok(FieldSpec { field, format })
}

#[cfg(test)]
mod tests;
