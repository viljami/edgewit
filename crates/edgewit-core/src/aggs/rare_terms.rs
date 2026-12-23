//! `rare_terms`: a bucket for each value that few documents have. OpenSearch counts with a filter that may leave a rare
//! value out; Edgewit counts every value.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/rare-terms/>

use super::{
    body::{number, refused, unknown},
    include::{self, IncludeExclude},
    request::AggKind,
};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind},
};

const NAME: &str = "rare_terms";
/// The most documents a rare value may have at all.
const CEILING: i64 = 100;

#[derive(Debug, Clone, PartialEq)]
pub struct Rare {
    /// The most documents a value may have.
    pub max_doc_count: u64,
    pub picks: Option<IncludeExclude>,
}

/// The parameters in `fields` of the aggregation `called` so.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown or invalid one.
pub(super) fn parse(called: &str, fields: &[&Field]) -> Result<AggKind, IndexError> {
    let mut rare = Rare {
        max_doc_count: 1,
        picks: None,
    };
    for field in fields {
        let refused = |why: String| {
            let cause = IndexError::illegal_argument(why);
            refused(NAME, field, field.value.pos, cause)
        };
        match field.name.as_str() {
            "max_doc_count" => {
                let count = match &field.value.kind {
                    Kind::Number(count) => count.as_i64(),
                    _ => field.value.as_text().parse().ok(),
                };
                let count = count.ok_or_else(|| {
                    refused(format!("For input string: \"{}\"", field.value.as_text()))
                })?;
                if count <= 0 {
                    return Err(refused(format!(
                        "[max_doc_count] must be greater than 0. Found [{count}] in [{called}]"
                    )));
                }
                if count > CEILING {
                    return Err(refused(format!(
                        "[max_doc_count] must be smallerthan {CEILING}in [{called}]"
                    )));
                }
                rare.max_doc_count = count.unsigned_abs();
            }
            "precision" => {
                if number(NAME, field)? < 0.000_01 {
                    return Err(refused("[precision] must be greater than 0.00001".into()));
                }
            }
            "include" | "exclude" => rare.picks = include::parse(NAME, rare.picks.take(), field)?,
            _ => return Err(unknown(NAME, field)),
        }
    }
    Ok(AggKind::RareTerms(rare))
}

#[cfg(test)]
mod tests;
