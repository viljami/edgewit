//! `match_none`: no document at all.
//! <https://docs.opensearch.org/3.10/query-dsl/match-all/>

use super::query::{Query, boost, object, unsupported};
use crate::{error::IndexError, json_tree::Node};

/// Why it finds nothing, as Lucene shows it.
pub const REASON: &str = "User requested \"match_none\" query.";

/// Parses `{"match_none": {}}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter, `number_format_exception` for a bad `boost`.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    for param in object("match_none", body)? {
        match param.name.as_str() {
            "boost" => {
                boost("match_none", &param.value)?;
            }
            "_name" => {}
            _ => return Err(unsupported("match_none", param)),
        }
    }
    Ok(Query::MatchNone)
}
