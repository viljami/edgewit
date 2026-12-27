//! The parts of an index expression, and what its exclusions take out (ADR 0360): in `logs-*,-logs-old`, `-logs-old`
//! takes a name out of what the parts before it reach. As in OpenSearch, a part that starts with `-` is an exclusion
//! only after a wildcard; before one it is a name.

use std::fmt;

use super::{IndexMeta, glob_matches};

/// A part of an index expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part<'a> {
    /// The name or wildcard, without the `-` of an exclusion.
    pub text: &'a str,
    pub excluded: bool,
}

impl fmt::Display for Part<'_> {
    /// As it is in the expression.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.excluded { "-" } else { "" };
        write!(f, "{sign}{}", self.text)
    }
}

/// The parts of `expr`, in order.
pub fn parts(expr: &str) -> impl Iterator<Item = Part<'_>> {
    let mut after_wildcard = false;
    expr.split(',').map(move |part| {
        let excluded = part.strip_prefix('-').filter(|_| after_wildcard);
        after_wildcard |= part.contains('*');
        Part {
            text: excluded.unwrap_or(part),
            excluded: excluded.is_some(),
        }
    })
}

/// A part that adds to what an expression reaches, with the exclusions after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Added<'a> {
    pub(crate) text: &'a str,
    without: Vec<&'a str>,
}

impl Added<'_> {
    /// Whether no exclusion takes out the index `meta`, reached by its own name.
    pub(crate) fn keeps(&self, meta: &IndexMeta) -> bool {
        !self
            .without
            .iter()
            .any(|part| *part == meta.name || part.contains('*') && meta.shown_to(part))
    }

    /// Whether no exclusion takes out the alias or data stream `name`.
    pub(crate) fn keeps_name(&self, name: &str) -> bool {
        !self.without.iter().any(|part| glob_matches(part, name))
    }
}

/// The parts of `expr` that add.
pub(crate) fn added(expr: &str) -> Vec<Added<'_>> {
    let mut added: Vec<Added<'_>> = Vec::new();
    for part in parts(expr) {
        if part.excluded {
            for earlier in &mut added {
                earlier.without.push(part.text);
            }
        } else {
            added.push(Added {
                text: part.text,
                without: Vec::new(),
            });
        }
    }
    added
}

#[cfg(test)]
mod tests;
