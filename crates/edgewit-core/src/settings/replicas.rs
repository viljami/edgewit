//! The settings of an index's replicas: `auto_expand_replicas`, and `replication.type` (ADR 0100).

use crate::error::IndexError;

/// How replicas follow their primary: `DOCUMENT` (each indexes every write) or `SEGMENT` (each copies the primary's
/// segments), fixed at creation (ADR 0100).
pub const REPLICATION_TYPE: &str = "index.replication.type";

/// Whether a `replication.type` value is `SEGMENT`; unset is `DOCUMENT`, as in OpenSearch.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for any other value, lower case included.
pub fn segment(value: Option<&str>) -> Result<bool, IndexError> {
    match value {
        None | Some("DOCUMENT") => Ok(false),
        Some("SEGMENT") => Ok(true),
        Some(other) => Err(IndexError::illegal_argument(format!(
            "Could not parse ReplicationStrategy for [{other}]"
        ))),
    }
}

/// The bounds of an `auto_expand_replicas` value: `None` for `false`, the upper bound `None` for `all`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for anything else.
pub(super) fn auto_expand_bounds(value: &str) -> Result<Option<(u32, Option<u32>)>, IndexError> {
    if value == "false" {
        return Ok(None);
    }
    let refused = || {
        IndexError::illegal_argument(format!(
            "failed to parse [index.auto_expand_replicas] from value: [{value}] at index -1"
        ))
    };
    let (min, max) = value.split_once('-').ok_or_else(refused)?;
    let min = min.parse().map_err(|_| refused())?;
    let max = if max == "all" {
        None
    } else {
        Some(max.parse().map_err(|_| refused())?)
    };
    Ok(Some((min, max)))
}

#[cfg(test)]
mod tests;
