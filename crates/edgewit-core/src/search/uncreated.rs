//! OpenSearch's error for a query that it cannot build on a shard: `failed to create query: <why>`, caused by the
//! exception that says why.

use super::compile::{Context, shard_error};
use crate::error::{ErrorKind, IndexError, is_of_opensearch};

/// What OpenSearch puts before the reason of the cause.
const PREFIX: &str = "failed to create query: ";

/// The error for a query that `cause` keeps from being built.
#[must_use]
pub fn by(ctx: &Context<'_>, cause: IndexError) -> IndexError {
    let why = format!("{PREFIX}{}", cause.reason);
    because(ctx, &why, cause)
}

/// The error with the reason `why` for a query that `cause` keeps from being built.
#[must_use]
pub fn because(ctx: &Context<'_>, why: &str, cause: IndexError) -> IndexError {
    // What a user may not do is a 403, and no fault of the query.
    if cause.kind == ErrorKind::SecurityException {
        return cause;
    }
    let error = shard_error(ctx, why.to_owned());
    if is_of_opensearch(cause.kind) {
        return error.rooted_in(cause);
    }
    error.with_caused_by(cause)
}

/// The error for a query that an illegal argument keeps from being built.
#[must_use]
pub fn refused(ctx: &Context<'_>, why: impl Into<String>) -> IndexError {
    by(ctx, IndexError::illegal_argument(why))
}

/// The error for a query that an object's state keeps from being built.
#[must_use]
pub fn state(ctx: &Context<'_>, why: impl Into<String>) -> IndexError {
    by(ctx, IndexError::of(ErrorKind::IllegalStateException, why))
}

/// `error` as OpenSearch gives it for a query that no search asks: its cause alone.
#[must_use]
pub fn bare(error: IndexError) -> IndexError {
    let cause = error
        .detail
        .as_ref()
        .and_then(|detail| detail.caused_by.clone());
    match cause {
        Some(cause) if error.reason.starts_with(PREFIX) => cause,
        _ => error,
    }
}
