//! What the cluster settings of SQL and PPL hold a statement to (ADR 0446), looked at when one is read or answered.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/settings/>

use std::sync::{PoisonError, RwLock};

/// What statements are held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most rows of an answer: `plugins.query.size_limit`.
    pub rows: u64,
    /// Whether a field shows all its values, not only the first: `plugins.query.field_type_tolerance`.
    pub shows_lists: bool,
    /// The most rows of the search that a PPL join reads, `None` for all: `plugins.ppl.join.subsearch_maxout`.
    pub join_rows: Option<u64>,
    /// The most rows of the search that an `in [...]` of PPL looks among, `None` for all: `plugins.ppl.subsearch.maxout`.
    pub listed_rows: Option<u64>,
    /// The most values of PPL's `values()`, `None` for all: `plugins.ppl.values.max.limit`.
    pub values: Option<usize>,
    /// The most matches of PPL's `rex`: `plugins.ppl.rex.max_match.limit`.
    pub matches: usize,
    /// Whether PPL has right, full and cross joins: `plugins.calcite.all_join_types.allowed`.
    pub allows_all_joins: bool,
    /// What `patterns` does where a query does not say.
    pub patterns: Patterns,
}

/// The options of `patterns`: `plugins.ppl.pattern.*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patterns {
    /// Whether the method is `brain`.
    pub is_brain: bool,
    /// Whether the mode is `aggregation`.
    pub is_grouped: bool,
    pub is_numbered: bool,
    pub samples: usize,
    /// How many lines are compared together.
    pub at_once: usize,
}

/// OpenSearch's defaults, but for the rows that a join and an `in [...]` read: OpenSearch stops at 50,000 and 10,000 without
/// a word.
pub const DEFAULT: Limits = Limits {
    rows: 10_000,
    shows_lists: true,
    join_rows: None,
    listed_rows: None,
    values: None,
    matches: 10,
    allows_all_joins: false,
    patterns: Patterns {
        is_brain: false,
        is_grouped: false,
        is_numbered: false,
        samples: 10,
        at_once: 100_000,
    },
};

/// Those of this node, as `PUT _cluster/settings` last set them.
static NODE: RwLock<Limits> = RwLock::new(DEFAULT);

/// Sets this node's.
pub fn set(limits: Limits) {
    *NODE.write().unwrap_or_else(PoisonError::into_inner) = limits;
}

/// This node's.
#[must_use]
pub fn node() -> Limits {
    *NODE.read().unwrap_or_else(PoisonError::into_inner)
}
