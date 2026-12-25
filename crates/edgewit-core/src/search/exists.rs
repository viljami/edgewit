//! `exists`: the documents with a value in a field.
//! <https://docs.opensearch.org/3.10/query-dsl/term/exists/>

use super::query::{Query, boost, object, unsupported};
use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
};

/// Parses `{"exists": {"field": "f"}}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter or a missing `field`.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let mut boost_value = 1.0;
    let mut field_name = None;
    for param in object("exists", body)? {
        match param.name.as_str() {
            "field" => {
                if let Kind::Null | Kind::Array(_) | Kind::Object(_) = param.value.kind {
                    let token = param.value.token();
                    let why = format!("[exists] unknown token [{token}] after [field]");
                    return Err(IndexError::parsing(why, param.value.pos));
                }
                field_name = Some(param.value.as_text());
            }
            "boost" => boost_value = boost("exists", &param.value)?,
            "_name" => {}
            _ => return Err(unsupported("exists", param)),
        }
    }
    let field = field_name
        .ok_or_else(|| IndexError::parsing("[exists] must be provided with a [field]", body.end))?;
    if field.is_empty() {
        return Err(IndexError::illegal_argument("field name is null or empty"));
    }
    Ok(Query::Exists {
        field,
        boost: boost_value,
    })
}
