//! `if_seq_no`, `if_primary_term` and `retry_on_conflict` in a URL (ADR 0105), with `version`, `version_type` and
//! `require_alias` (ADR 0303).

use edgewit_core::{error::IndexError, if_match::IfMatch, java_number};

use super::wanted;
use crate::{error::OpenSearchError, params};

/// The parameters of a conditional write of one document.
pub(crate) const PARAMS: &[&str] = &["if_seq_no", "if_primary_term", "version", "version_type"];

/// Whether an index request must go through an alias.
pub(crate) const REQUIRE_ALIAS: &str = "require_alias";

/// How often `_update` tries again after a conflict.
pub(crate) const RETRY: &str = "retry_on_conflict";

/// The condition in `query`; whether it is complete is for the request to check.
pub(crate) fn parse(query: &[(String, String)]) -> Result<IfMatch, OpenSearchError> {
    let mut if_match = IfMatch::at(wanted::version(query)?);
    if_match.alias_only = params::boolean(query, REQUIRE_ALIAS)?.unwrap_or_default();
    if let Some(seq_no) = number(query, PARAMS[0], "long")? {
        if_match.set_seq_no(seq_no)?;
    }
    if let Some(term) = number(query, PARAMS[1], "long")? {
        if_match.set_primary_term(term)?;
    }
    Ok(if_match)
}

/// `retry_on_conflict` in `query`, 0 without.
pub(crate) fn retries(query: &[(String, String)]) -> Result<i64, OpenSearchError> {
    Ok(number(query, RETRY, "int")?.unwrap_or_default())
}

/// The last `name` as Java's `kind` of number.
pub(crate) fn number(
    query: &[(String, String)],
    name: &str,
    kind: &str,
) -> Result<Option<i64>, OpenSearchError> {
    let Some(text) = params::last(query, name) else {
        return Ok(None);
    };
    java_number::parse_long(text)
        .filter(|number| kind != "int" || i32::try_from(*number).is_ok())
        .map(Some)
        .ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "Failed to parse {kind} parameter [{name}] with value [{text}]"
            ))
            .with_caused_by(IndexError::number_format(text))
            .into()
        })
}
