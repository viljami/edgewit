//! `exists`: the documents with a value in a field.
//! <https://docs.opensearch.org/3.10/query-dsl/term/exists/>

use super::query::{Query, boost, object, unsupported};
use crate::{error::IndexError, json_tree::Node};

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
            "field" => field_name = param.value.as_str().map(str::to_owned),
            "boost" => boost_value = boost("exists", &param.value)?,
            "_name" => {}
            _ => return Err(unsupported("exists", param)),
        }
    }
    let field = field_name
        .ok_or_else(|| IndexError::parsing("[exists] must be provided with a [field]", body.pos))?;
    if field.is_empty() {
        return Err(IndexError::illegal_argument("field name is null or empty"));
    }
    Ok(Query::Exists {
        field,
        boost: boost_value,
    })
}
