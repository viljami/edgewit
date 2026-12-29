//! How long a query string may be, and how deep its groups may nest (ADR 0444): `search.query.max_query_string_length`,
//! `search.query.max_query_string_length_monitor_only` and `search.query.max_query_nesting_depth`, looked at before the
//! string is read.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/query-string/>

use std::sync::{PoisonError, RwLock};

/// The deepest groups that Edgewit reads, whatever the setting says: deeper ones could overflow its stack.
pub const DEEPEST: usize = 400;

/// What a query string is held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// How many UTF-16 units it may have.
    pub length: usize,
    /// Whether a longer one is only logged.
    pub logs_only: bool,
    /// How deep its groups may nest.
    pub depth: usize,
}

/// OpenSearch's defaults.
pub const DEFAULT: Limits = Limits {
    length: 32_000,
    logs_only: false,
    depth: 200,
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

/// Refuses `text` when it is longer or deeper than this node reads.
///
/// # Errors
///
/// OpenSearch's reason.
pub(super) fn check(text: &str) -> Result<(), String> {
    node().check(text)
}

impl Limits {
    fn check(self, text: &str) -> Result<(), String> {
        let depth = depth(text);
        if depth > self.depth {
            return Err(too_deep(self.depth, depth));
        }
        let length = text.encode_utf16().count();
        if length <= self.length {
            return Ok(());
        }
        let why = format!(
            "Query string length exceeds max allowed length {} (search.query.max_query_string_length); actual length: \
             {length}",
            self.length
        );
        if self.logs_only {
            tracing::warn!("{why}");
            return Ok(());
        }
        Err(why)
    }
}

/// OpenSearch's reason for groups nested `depth` deep where `most` is the most allowed.
pub(super) fn too_deep(most: usize, depth: usize) -> String {
    format!(
        "Query string parenthesis nesting depth exceeds max allowed depth {most} \
         (search.query.max_query_nesting_depth); actual depth: {depth}"
    )
}

/// Whether `why` a string is not read is its size.
pub(super) fn is_reason(why: &str) -> bool {
    why.contains("(search.query.max_query_")
}

/// How many brackets are open at most, those between quotes left out. As in OpenSearch, an escaped sign counts too, and
/// one that closes nothing makes room for another.
fn depth(text: &str) -> usize {
    let (mut deepest, mut open, mut quoted) = (0_isize, 0_isize, false);
    for sign in text.bytes() {
        match sign {
            b'"' => quoted = !quoted,
            b'(' if !quoted => {
                open += 1;
                deepest = deepest.max(open);
            }
            b')' if !quoted => open -= 1,
            _ => {}
        }
    }
    deepest.unsigned_abs()
}

#[cfg(test)]
mod tests;
