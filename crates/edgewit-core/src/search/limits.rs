//! How large one query may be, as OpenSearch 3 limits it: the clauses of one `bool`
//! (`indices.query.bool.max_clause_count`, 1024), the values of one `terms` query (`index.max_terms_count`, 65,536)
//! and the length of a regular expression (`index.max_regex_length`, 1000).
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/search-settings/>

use std::sync::atomic::{AtomicUsize, Ordering};

use super::compile::{Context, shard_error};
use crate::error::IndexError;

/// OpenSearch's `indices.query.bool.max_clause_count` default.
pub const MAX_CLAUSES: usize = 1024;

/// The node's `indices.query.bool.max_clause_count`, as `PUT _cluster/settings` last set it.
static CLAUSES: AtomicUsize = AtomicUsize::new(MAX_CLAUSES);

/// Sets this node's `indices.query.bool.max_clause_count`.
pub fn set_max_clauses(limit: usize) {
    CLAUSES.store(limit, Ordering::Relaxed);
}

/// How many clauses one `bool` may hold.
#[must_use]
pub fn max_clauses() -> usize {
    CLAUSES.load(Ordering::Relaxed)
}

/// Whether one `bool` may not hold `clauses` clauses.
#[must_use]
pub fn too_many(clauses: usize) -> bool {
    clauses > max_clauses()
}

/// Refuses a `bool`, or a `match` of `clauses` words, that is too large.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` with Lucene's reason.
pub fn check_clauses(ctx: &Context<'_>, clauses: usize) -> Result<(), IndexError> {
    if too_many(clauses) {
        let limit = max_clauses();
        return Err(shard_error(
            ctx,
            format!("failed to create query: maxClauseCount is set to {limit}"),
        ));
    }
    Ok(())
}

/// Refuses a `bool` of `clauses` clauses, those of nested ones that Lucene takes in included.
///
/// # Errors
///
/// Lucene's `too_many_clauses`.
pub fn check_bool(clauses: usize) -> Result<(), IndexError> {
    let limit = max_clauses();
    if clauses > limit {
        return Err(IndexError::too_many_clauses(limit));
    }
    Ok(())
}

/// Refuses a query of `clauses` clauses in all its `bool`s. Lucene looks at the limit before it counts a clause, so it
/// takes one more than the limit.
///
/// # Errors
///
/// Lucene's `too_many_nested_clauses`.
pub fn check_tree(clauses: usize) -> Result<(), IndexError> {
    let limit = max_clauses();
    if clauses > limit.saturating_add(1) {
        return Err(IndexError::too_many_nested_clauses(limit));
    }
    Ok(())
}

/// Refuses a `terms` query with more than the index's `max_terms_count` values.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception`.
pub fn check_terms(ctx: &Context<'_>, values: usize) -> Result<(), IndexError> {
    let limit = ctx.limits.max_terms();
    if values > limit {
        return Err(shard_error(
            ctx,
            format!(
                "failed to create query: The number of terms [{values}] used in the Terms Query request has \
                 exceeded the allowed maximum of [{limit}]. This maximum can be set by changing the \
                 [index.max_terms_count] index level setting."
            ),
        ));
    }
    Ok(())
}

/// Refuses a regular expression longer than the index's `max_regex_length`, before anything reads it. `used_in` is
/// where OpenSearch says it was: `Regexp Query request` or `[query_string]`.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception`.
pub fn check_regex(ctx: &Context<'_>, regex: &str, used_in: &str) -> Result<(), IndexError> {
    let limit = ctx.limits.max_regex();
    // Java counts a character outside the basic plane, such as an emoji, as two.
    let length = regex.encode_utf16().count();
    if length > limit {
        return Err(shard_error(
            ctx,
            format!(
                "failed to create query: The length of regex [{length}] used in the {used_in} has exceeded the allowed \
                 maximum of [{limit}]. This maximum can be set by changing the [index.max_regex_length] index level \
                 setting."
            ),
        ));
    }
    Ok(())
}
