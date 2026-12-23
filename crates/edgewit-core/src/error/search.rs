//! The errors of a search past one of the node's limits.

use super::{Detail, ErrorKind, IndexError};
use crate::aggs::script::Script;

impl IndexError {
    /// OpenSearch's `too_many_buckets_exception`: an aggregation would create more than `max` buckets.
    #[must_use]
    pub fn too_many_buckets(max: usize, count: usize) -> Self {
        Self::of_kind(
            ErrorKind::TooManyBucketsException,
            format!(
                "Trying to create too many buckets. Must be less than or equal to: [{max}] but was [{count}]. This limit \
                 can be set by changing the [search.max_buckets] cluster level setting."
            ),
        )
        .with_metadata("max_buckets", max.to_string())
    }

    /// Lucene's refusal of a `bool` with more than `max` clauses, those of nested ones it takes in included.
    #[must_use]
    pub fn too_many_clauses(max: usize) -> Self {
        Self::of_kind(
            ErrorKind::TooManyClauses,
            format!("maxClauseCount is set to {max}"),
        )
    }

    /// Lucene's refusal of a query whose `bool`s hold too many clauses together for a limit of `max`.
    #[must_use]
    pub fn too_many_nested_clauses(max: usize) -> Self {
        Self::of_kind(
            ErrorKind::TooManyNestedClauses,
            format!("Query contains too many nested clauses; maxClauseCount is set to {max}"),
        )
    }

    /// The error of a search as a whole: a limit passed while the shards' answers were put together is the cause of
    /// a `search_phase_execution_exception` that names no shard. Any other error stays as it is.
    #[must_use]
    pub fn at_reduce(self) -> Self {
        if !matches!(
            self.kind,
            ErrorKind::TooManyBucketsException | ErrorKind::CircuitBreakingException
        ) {
            return self;
        }
        self.in_reduce()
    }

    /// The `search_phase_execution_exception` of a search that failed for this reason once its shards had answered.
    #[must_use]
    pub fn in_reduce(self) -> Self {
        Self {
            detail: Some(Box::new(Detail {
                caused_by: Some(self),
                ..Detail::default()
            })),
            ..Self::of_kind(ErrorKind::SearchPhaseExecutionException, "")
        }
    }

    /// OpenSearch's `script_exception` for an aggregation's `script` that stopped, with why.
    #[must_use]
    pub fn script(script: &Script, (kind, reason): (ErrorKind, &str)) -> Self {
        Self::of_kind(ErrorKind::ScriptException, "runtime error")
            .with_metadata("script", script.source.clone())
            .with_metadata("lang", script.lang.name())
            .with_caused_by(Self::of_kind(kind, reason))
    }

    /// Why a search failed: the reason of what a `search_phase_execution_exception` wraps, or its own.
    #[must_use]
    pub fn failure(&self) -> &str {
        self.detail
            .as_ref()
            .and_then(|detail| detail.cause.as_ref().or(detail.caused_by.as_ref()))
            .map_or(&self.reason, |inner| inner.reason.as_str())
    }
}

#[cfg(test)]
mod tests;
