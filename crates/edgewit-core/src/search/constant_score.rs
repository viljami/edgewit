//! `constant_score` (OpenSearch Dashboards' surrounding-documents view): its `filter`, every match scored `boost`.
//! <https://docs.opensearch.org/3.10/query-dsl/compound/constant-score/>

use super::query::{self, Query, boost, unsupported};
use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
};

/// Parses `{"constant_score": {"filter": {…}, "boost": 1.2}}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter or a missing `filter`.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let Some(params) = body.fields() else {
        return Err(IndexError::parsing(
            "[constant_score] query malformed, no start_object after query name",
            body.pos,
        ));
    };
    let (mut filter, mut weight) = (None, 1.0);
    for param in params {
        match param.name.as_str() {
            "filter" => {
                if let Kind::Array(_) | Kind::Null = param.value.kind {
                    let why = format!("unexpected token [{}]", param.value.token());
                    return Err(IndexError::parsing(why, param.value.pos));
                }
                filter = Some(query::inner("constant_score", param)?);
            }
            "boost" => weight = boost("constant_score", &param.value)?,
            "_name" => {}
            _ => return Err(unsupported("constant_score", param)),
        }
    }
    let filter = filter.ok_or_else(|| {
        IndexError::parsing("[constant_score] requires a 'filter' element", body.end)
    })?;
    Ok(Query::ConstantScore {
        filter: Box::new(filter),
        boost: weight,
    })
}
