//! The memory a statement keeps on the node that is asked (ADR 0330): its groups, and its rows. It counts towards the
//! limit of all searches (ADR 0103), across the threads that the statement moves between while its searches run.

use serde_json::Value;

use super::{Failure, SqlError, expression::Dialect};
use crate::{
    breaker::{self, Held},
    error::IndexError,
    ppl, stop,
};

/// How much a statement may grow between two looks at the limit.
const STEP: usize = 64 << 10;

/// What a statement keeps so far, given back when this is dropped.
#[derive(Debug, Default)]
pub struct Kept {
    held: Vec<Held>,
    /// What was not counted towards the limit yet.
    pub(super) rest: usize,
}

impl Kept {
    /// Counts `bytes` more, kept for `what` in a statement in `dialect`.
    ///
    /// # Errors
    ///
    /// OpenSearch's 429 `CircuitBreakingException`, when the searches of the node would keep more than they may.
    pub fn grew(&mut self, bytes: usize, what: &str, dialect: Dialect) -> Result<(), SqlError> {
        self.rest = self.rest.saturating_add(bytes);
        if self.rest >= STEP {
            self.held.push(hold(self.rest, what, dialect)?);
            self.rest = 0;
        }
        Ok(())
    }
}

/// Counts `bytes` that a statement in `dialect` keeps for `what`, until the answer is dropped.
///
/// # Errors
///
/// Those of [`Kept::grew`].
pub fn hold(bytes: usize, what: &str, dialect: Dialect) -> Result<Held, SqlError> {
    breaker::hold(bytes, what).map_err(|error| refused(error, dialect))
}

/// About how many bytes `rows` keep until they are sent: themselves, and their text.
#[must_use]
pub fn size_sent(rows: &[Vec<Value>]) -> usize {
    rows.iter().flatten().map(breaker::size_sent).sum()
}

/// Checks that somebody still waits for the statement, which may compute for long without a search.
///
/// # Errors
///
/// OpenSearch's `task_cancelled_exception` when nobody does.
pub fn check(dialect: Dialect) -> Result<(), SqlError> {
    stop::check().map_err(|error| refused(error, dialect))
}

fn refused(error: IndexError, dialect: Dialect) -> SqlError {
    let failure = Failure {
        status: 429,
        kind: "circuit_breaking_exception".to_owned(),
        reason: error.reason,
        index: None,
    };
    match dialect {
        Dialect::Sql => SqlError::engine(&failure),
        Dialect::Ppl => ppl::engine(&failure),
    }
}

#[cfg(test)]
mod tests;
