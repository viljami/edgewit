//! Lists, objects and `null` where a query takes one value. OpenSearch's parsers refuse them in their own words, by the kind of
//! what they read and before they look at the name of the parameter.

use super::wrapped;
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node, Pos},
    search::params,
};

/// OpenSearch's error for the first parameter of the query `clause` with a list or an object where the query takes one value.
pub(super) fn misplaced(clause: &Field) -> Option<IndexError> {
    let query = clause.name.as_str();
    let params = clause.value.fields()?;
    let refused = |param: &Field| refusal(query, param);
    match query {
        "fuzzy" => params.first()?.value.fields()?.iter().find_map(refused),
        "terms" => second_field(params),
        _ => params.iter().find_map(refused),
    }
}

/// OpenSearch's error for `node`, a query without a name.
pub(super) fn empty(node: &Node) -> IndexError {
    let (line, col) = (node.pos.line, node.pos.col + 1);
    let why = format!("query malformed, empty clause found at [{line}:{col}]");
    IndexError::illegal_argument(why).read_at(node.end)
}

/// OpenSearch's error for a `second` query behind the `first`.
pub(super) fn more(first: &Field, second: &Field) -> IndexError {
    let name = &first.name;
    let why = format!("[{name}] malformed query, expected [END_OBJECT] but found [FIELD_NAME]");
    IndexError::parsing(why, second.pos)
}

/// What the query `name` says of `param`, if it cannot take that kind of value there.
fn refusal(name: &str, param: &Field) -> Option<IndexError> {
    let (key, pos) = (param.name.as_str(), param.value.pos);
    let token = param.value.token();
    let unknown = || format!("[{name}] unknown token [{token}] after [{key}]");
    let unsupported = || format!("[{name}] query does not support [{key}]");
    let why = match (name, &param.value.kind) {
        ("fuzzy", Kind::Null | Kind::Array(_) | Kind::Object(_)) => {
            format!("[fuzzy] unexpected token [{token}] after [{key}]")
        }
        ("multi_match", Kind::Null | Kind::Object(_)) if key == "fields" => unsupported(),
        ("query_string", Kind::String(_) | Kind::Number(_) | Kind::Bool(_)) if key == "fields" => {
            unsupported()
        }
        ("simple_query_string", Kind::String(_) | Kind::Number(_) | Kind::Bool(_))
            if key == "fields" =>
        {
            "[simple_query_string] unsupported field [fields]".to_owned()
        }
        ("multi_match", Kind::Array(_)) if key != "fields" => unknown(),
        ("query_string" | "simple_query_string", Kind::Array(_)) if key != "fields" => {
            unsupported()
        }
        ("multi_match" | "query_string" | "simple_query_string" | "exists", Kind::Object(_))
        | ("exists", Kind::Null | Kind::Array(_)) => unknown(),
        ("dis_max", Kind::Object(_) | Kind::Array(_)) if key != "queries" => unsupported(),
        ("constant_score", Kind::Object(_)) if key != "filter" => unsupported(),
        ("constant_score", Kind::Null | Kind::Array(_)) if key != "filter" => {
            format!("unexpected token [{token}]")
        }
        ("nested", Kind::Object(_)) if !["query", "inner_hits"].contains(&key) => unsupported(),
        (
            "bool" | "ids" | "match_all",
            Kind::Null | Kind::Bool(_) | Kind::Array(_) | Kind::Object(_),
        ) if key == "boost" => return Some(kindless(name, param)),
        ("bool", Kind::Array(_) | Kind::Object(_)) if key == "minimum_should_match" => {
            return Some(kindless(name, param));
        }
        ("bool", Kind::Null | Kind::Number(_) | Kind::Array(_) | Kind::Object(_))
            if key == "adjust_pure_negative" =>
        {
            return Some(kindless(name, param));
        }
        _ => return None,
    };
    Some(IndexError::parsing(why, pos))
}

/// The refusal of the parsers that know the kinds of value each parameter takes.
fn kindless(name: &str, param: &Field) -> IndexError {
    let error = params::refused(name, param);
    if name == "bool" {
        return error;
    }
    wrapped(error, &param.value)
}

/// The refusal of a `boost` that `terms` takes for a second field.
fn second_field(params: &[Field]) -> Option<IndexError> {
    let is_field = |param: &Field| !["boost", "_name", "value_type"].contains(&param.name.as_str());
    let at = params.iter().position(|param| param.name == "boost")?;
    let first = params[..at].iter().find(|param| is_field(param))?;
    let refused = |why: String, pos: Pos| Some(IndexError::parsing(why, pos));
    match params[at].value.kind {
        Kind::Array(_) => refused(
            "[terms] query does not support multiple fields".to_owned(),
            params[at].value.pos,
        ),
        Kind::Object(_) => refused(
            format!(
                "[terms] query does not support more than one field. Already got: [{}] but also found [boost]",
                first.name
            ),
            params[at].value.pos,
        ),
        _ => None,
    }
}
