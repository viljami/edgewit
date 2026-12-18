//! `nested` (OpenSearch Dashboards' saved-object reference search). Edgewit stores a `nested` field as an object
//! (spec §5 limitations), so the inner query runs on the whole document: clauses on one nested object may match
//! values of different objects of the same document.
//! <https://docs.opensearch.org/3.10/query-dsl/joining/nested/>

use super::query::{self, Bool, Query, boost, unsupported};
use crate::{error::IndexError, json_tree::Node};

/// Parses `{"nested": {"path": "p", "query": {…}}}` with `score_mode`, `ignore_unmapped`, `inner_hits` and `boost`
/// accepted.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter, `illegal_argument_exception` for a missing `path` or
/// `query`.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let Some(params) = body.fields() else {
        return Err(IndexError::parsing(
            "[nested] query malformed, no start_object after query name",
            body.pos,
        ));
    };
    let (mut path, mut inner, mut weight) = (false, None, 1.0);
    for param in params {
        match param.name.as_str() {
            "path" => path = true,
            "query" => inner = Some(query::parse(&param.value)?),
            "boost" => weight = boost("nested", &param.value)?,
            "score_mode" | "ignore_unmapped" | "inner_hits" | "_name" => {}
            _ => return Err(unsupported("nested", param)),
        }
    }
    if !path {
        return Err(IndexError::illegal_argument(
            "[nested] requires 'path' field",
        ));
    }
    let inner =
        inner.ok_or_else(|| IndexError::illegal_argument("[nested] requires 'query' field"))?;
    Ok(Query::Bool(Bool {
        must: vec![inner],
        boost: weight,
        ..Bool::default()
    }))
}
