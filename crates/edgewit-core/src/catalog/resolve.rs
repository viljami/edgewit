//! Index expressions: which indices a comma list of names, aliases and wildcards reaches, hidden ones included
//! (`index.hidden` and `expand_wildcards`, ADR 0110).

use std::collections::BTreeSet;

use super::{IndexMeta, Indices, glob_matches};
use crate::{alias, data_stream, error::IndexError};

/// In a wildcard, two stars match what one does, and reach hidden indices too. [`with_hidden`] writes them.
const HIDDEN_TOO: &str = "**";

/// `expr` with wildcards that reach hidden indices too. The answer is an expression like any other, so everything
/// that reads it, the permission check and the other nodes included, sees the same indices.
#[must_use]
pub fn with_hidden(expr: &str) -> String {
    if expr == "_all" {
        return HIDDEN_TOO.to_owned();
    }
    expr.replace('*', HIDDEN_TOO)
}

/// The part of an expression as the client sent it, for a message: without the mark of [`with_hidden`].
#[must_use]
pub fn as_sent(part: &str) -> String {
    part.replace(HIDDEN_TOO, "*")
}

/// Whether `expand_wildcards` with the value `states` makes wildcards reach hidden indices: each state adds to the
/// ones before it, and `none` takes them all back.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for an unknown state.
pub fn asks_for_hidden(states: &str) -> Result<bool, IndexError> {
    let (mut open, mut hidden) = (false, false);
    for state in states.split(',').filter(|state| !state.is_empty()) {
        match state {
            "open" => open = true,
            "closed" => {}
            "hidden" => hidden = true,
            "all" => (open, hidden) = (true, true),
            "none" => (open, hidden) = (false, false),
            _ => {
                return Err(IndexError::illegal_argument(format!(
                    "No valid expand wildcard value [{state}]"
                )));
            }
        }
    }
    Ok(open && hidden)
}

impl IndexMeta {
    /// The data stream this is a backing index of.
    #[must_use]
    pub fn stream(&self) -> Option<&str> {
        self.data_stream
            .as_ref()
            .map(|backing| backing.stream.as_str())
    }

    /// Whether `name` is this index's name, one of its aliases or its data stream.
    #[must_use]
    pub fn is_named(&self, name: &str) -> bool {
        self.name == name || self.aliases.contains_key(name) || self.stream() == Some(name)
    }

    /// Whether the wildcard `pattern` reaches this index by its name. It reaches a hidden index when both start with a
    /// dot, or when the pattern is [`with_hidden`].
    #[must_use]
    pub fn shown_to(&self, pattern: &str) -> bool {
        glob_matches(pattern, &self.name)
            && (!self.settings.hidden()
                || pattern.starts_with('.') && self.name.starts_with('.')
                || pattern.contains(HIDDEN_TOO))
    }
}

/// Whether `part` of an expression is a wildcard, `_all` included.
fn is_glob(part: &str) -> bool {
    part == "_all" || part.contains('*')
}

/// What a name or glob can match besides indices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Reach {
    Indices,
    /// Aliases too, standing for their indices.
    Aliases,
    /// Aliases and data streams, standing for their backing indices.
    Streams,
}

/// [`Catalog::resolve`] over `indices`, for callers that already hold the lock.
pub(crate) fn resolve_in(
    indices: &Indices,
    expr: &str,
    reach: Reach,
) -> Result<Vec<String>, IndexError> {
    let aliases = reach >= Reach::Aliases;
    let mut names = BTreeSet::new();
    let is_list = expr.contains(',');
    for part in expr.split(',') {
        if is_list && part.starts_with('_') {
            return Err(IndexError::invalid_name(part, "must not start with '_'"));
        }
        if is_glob(part) {
            names.extend(
                indices
                    .values()
                    .filter(|meta| meta.shown_to(part))
                    .map(|meta| meta.name.clone()),
            );
            if aliases && part != "_all" {
                names.extend(
                    indices
                        .values()
                        .filter(|meta| meta.aliases.keys().any(|name| glob_matches(part, name)))
                        .map(|meta| meta.name.clone()),
                );
            }
            if reach == Reach::Streams {
                names.extend(
                    indices
                        .values()
                        .filter(|meta| meta.stream().is_some_and(|name| glob_matches(part, name)))
                        .map(|meta| meta.name.clone()),
                );
            }
        } else if indices.contains_key(part) {
            names.insert(part.to_owned());
        } else if aliases && alias::exists(indices, part) {
            names.extend(
                alias::members(indices, part)
                    .into_iter()
                    .map(|meta| meta.name.clone()),
            );
        } else if reach == Reach::Streams && data_stream::exists(indices, part) {
            names.extend(
                data_stream::members(indices, part)
                    .into_iter()
                    .map(|meta| meta.name.clone()),
            );
        } else {
            return Err(IndexError::not_found(part));
        }
    }
    Ok(names.into_iter().collect())
}

#[cfg(test)]
mod tests;
