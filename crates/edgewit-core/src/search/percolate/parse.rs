//! `percolate` as a request gives it.

use std::sync::Arc;

use super::Percolate;
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node},
    search::{
        full_text::text,
        query::{Query, boost, object},
        shape_query::indexed::{FOUND, REFUSED, refusal},
    },
};

const NAME: &str = "percolate";
/// The ways to give a document.
const GIVEN: [&str; 3] = ["document", "documents", "id"];

/// Parses `{"percolate": {"field": "query", "document": {…}}}` with `documents` or `index` and `id` in the place of
/// `document`, and `name` and `boost`. The server has put the document with that `id` into the request
/// ([`crate::search::shape_query::indexed`]).
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown parameter or one of the wrong kind, and
/// `illegal_argument_exception` without a field, or without exactly one way to give a document.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let (mut field, mut name, mut index) = (None, None, None);
    let mut documents: Vec<Arc<str>> = Vec::new();
    let mut given = Vec::new();
    let mut weight = 1.0;
    let mut found = None;
    for param in object(NAME, body)? {
        let node = &param.value;
        given.extend(GIVEN.into_iter().find(|name| *name == param.name));
        match param.name.as_str() {
            "field" => field = Some(string(param)?),
            "name" => name = Some(string(param)?),
            "_name" | "id" | "routing" | "preference" => drop(string(param)?),
            "index" => index = Some(string(param)?),
            "version" => drop(version(param)?),
            "boost" => weight = boost(NAME, node)?,
            "document" => match &node.kind {
                Kind::Object(_) => documents.push(node.to_text().into()),
                _ => return Err(refused(param)),
            },
            "documents" => match &node.kind {
                Kind::Object(_) => documents.push(node.to_text().into()),
                Kind::Array(items) => {
                    documents.extend(items.iter().map(|item| Arc::from(item.to_text())));
                }
                _ => return Err(refused(param)),
            },
            FOUND => found = Some(Ok(node.to_text())),
            REFUSED => found = Some(Err(refusal(&node.to_value()))),
            other => {
                return Err(IndexError::x_content(
                    param.pos,
                    NAME,
                    &format!("unknown field [{other}]"),
                    None,
                ));
            }
        }
    }
    let field = field.ok_or_else(|| IndexError::illegal_argument("Required [field]"))?;
    given.sort_unstable();
    given.dedup();
    match given.as_slice() {
        [] => {
            return Err(IndexError::illegal_argument(
                "Required one of fields [document, documents, id], but none were specified. ",
            ));
        }
        ["id"] if index.is_none() => {
            let why = IndexError::illegal_argument("[index] is a required argument");
            let what = "Failed to build [percolate] after last required field arrived";
            return Err(
                IndexError::of_kind(ErrorKind::XContentParseException, what).with_caused_by(why)
            );
        }
        ["id"] => documents.extend(found.transpose()?.map(Arc::from)),
        [_] => {}
        several => {
            return Err(IndexError::illegal_argument(format!(
                "The following fields are not allowed together: [{}] ",
                several.join(", ")
            )));
        }
    }
    if documents.is_empty() {
        return Err(IndexError::of(
            ErrorKind::ActionRequestValidationException,
            "Validation Failed: 1: index is missing;2: id is missing;",
        ));
    }
    Ok(Query::Percolate(Percolate {
        field,
        name,
        documents,
        boost: weight,
    }))
}

fn string(param: &Field) -> Result<String, IndexError> {
    match &param.value.kind {
        Kind::String(text) => Ok(text.clone()),
        _ => Err(refused(param)),
    }
}

fn version(param: &Field) -> Result<i64, IndexError> {
    let given = match &param.value.kind {
        Kind::Number(_) | Kind::String(_) => text(&param.value),
        _ => return Err(refused(param)),
    };
    given.parse().map_err(|_| {
        let why = IndexError::illegal_argument(format!("For input string: \"{given}\""));
        IndexError::x_content(
            param.value.pos,
            NAME,
            "failed to parse field [version]",
            Some(why),
        )
    })
}

/// OpenSearch's error for a value that is not of the kind that `param` takes.
fn refused(param: &Field) -> IndexError {
    let what = format!(
        "{} doesn't support values of type: {}",
        param.name,
        param.value.token()
    );
    IndexError::x_content(param.value.pos, NAME, &what, None)
}

#[cfg(test)]
mod tests;
