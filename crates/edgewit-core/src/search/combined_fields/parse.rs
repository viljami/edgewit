//! `combined_fields` as a request gives it.

use super::CombinedFields;
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node, Pos},
    search::{
        full_text::Operator,
        params::{failed, refused, required, string, unknown},
        query::{self, Query},
    },
};

const NAME: &str = "combined_fields";

/// Parses `{"combined_fields": {"query": "tasty food", "fields": ["title^2", "body"], "operator": "and"}}`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for a parameter that it does not have or one of the wrong kind, and
/// `illegal_argument_exception` without a `query`.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let mut text = None;
    let mut parsed = CombinedFields {
        query: String::new(),
        fields: Vec::new(),
        operator: Operator::Or,
        minimum_should_match: None,
        boost: 1.0,
    };
    for param in query::object(NAME, body)? {
        match param.name.as_str() {
            "query" => text = Some(string(NAME, param)?),
            "fields" => parsed.fields = fields(param)?,
            "operator" => parsed.operator = operator(param)?,
            "minimum_should_match" => {
                parsed.minimum_should_match = match &param.value.kind {
                    Kind::Null => None,
                    Kind::Array(_) | Kind::Object(_) => return Err(refused(NAME, param)),
                    _ => Some(param.value.as_text()),
                }
            }
            "boost" => {
                let (Kind::Number(_) | Kind::String(_)) = &param.value.kind else {
                    return Err(refused(NAME, param));
                };
                let boost = query::boost(NAME, &param.value);
                parsed.boost = boost.map_err(|why| failed(NAME, param, why))?;
            }
            "_name" => {
                string(NAME, param)?;
            }
            _ => return Err(unknown(NAME, param)),
        }
    }
    parsed.query = required(text, "query")?;
    Ok(Query::CombinedFields(parsed))
}

fn operator(param: &Field) -> Result<Operator, IndexError> {
    let name = string(NAME, param)?.to_uppercase();
    match name.as_str() {
        "OR" => Ok(Operator::Or),
        "AND" => Ok(Operator::And),
        _ => {
            let why = format!("No enum constant org.opensearch.index.query.Operator.{name}");
            Err(failed(NAME, param, IndexError::illegal_argument(why)))
        }
    }
}

/// One name or a list, each `name` or `name^weight`. As in OpenSearch, a name without a weight keeps the one from before, and
/// one with a weight replaces it.
fn fields(param: &Field) -> Result<Vec<(String, f32)>, IndexError> {
    let unread = |pos, why| {
        let what = format!("failed to parse field [{}]", param.name);
        IndexError::x_content(pos, NAME, &what, Some(why))
    };
    // The names are read once the list is over.
    let (names, end) = match &param.value.kind {
        Kind::Array(items) => (items.as_slice(), param.value.end),
        Kind::Null | Kind::Object(_) => return Err(refused(NAME, param)),
        _ => (std::slice::from_ref(&param.value), param.value.pos),
    };
    if let Some(node) = names
        .iter()
        .find(|node| matches!(node.kind, Kind::Null | Kind::Array(_) | Kind::Object(_)))
    {
        let why = if node.kind == Kind::Null {
            let Pos { line, col } = node.pos;
            let why = format!("Can't get text on a VALUE_NULL at {line}:{col}");
            IndexError::of(ErrorKind::IllegalStateException, why)
        } else {
            IndexError::parsing(
                format!("expected value but got [{}]", node.token()),
                node.pos,
            )
        };
        return Err(unread(node.pos, why));
    }
    let mut fields: Vec<(String, f32)> = Vec::with_capacity(names.len());
    for text in names.iter().map(Node::as_text) {
        let (name, weight) = match text.split_once('^') {
            Some((name, weight)) => {
                let parsed = weight.trim().parse();
                (
                    name,
                    Some(parsed.map_err(|_| unread(end, IndexError::number_format(weight)))?),
                )
            }
            None => (text.as_str(), None),
        };
        match fields.iter_mut().find(|(other, _)| other == name) {
            Some((_, before)) => *before = weight.unwrap_or(*before),
            None => fields.push((name.to_owned(), weight.unwrap_or(1.0))),
        }
    }
    Ok(fields)
}
