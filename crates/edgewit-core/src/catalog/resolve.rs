//! Index expressions: which indices a comma list of names, aliases and wildcards reaches, hidden ones included
//! (`index.hidden` and `expand_wildcards`, ADR 0110).

use std::collections::BTreeSet;

use super::{Catalog, IndexMeta, Indices, States, as_sent, glob_matches, states::reaches_hidden};
use crate::{alias, data_stream, error::IndexError};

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
    /// dot, or when the pattern says so, and an index in another state than the pattern names never ([`States`]).
    #[must_use]
    pub fn shown_to(&self, pattern: &str) -> bool {
        glob_matches(pattern, &self.name)
            && self.state_shown_to(pattern)
            && (!self.settings.hidden()
                || pattern.starts_with('.') && self.name.starts_with('.')
                || match States::of(pattern) {
                    Some(states) => states.hidden,
                    None => reaches_hidden(pattern),
                })
    }

    /// Whether the wildcard `pattern` reaches indices that are open or closed as this one is.
    #[must_use]
    pub fn state_shown_to(&self, pattern: &str) -> bool {
        States::of(pattern).is_none_or(|states| states.include(self.closed))
    }

    /// Whether the wildcard `pattern` reaches this index by its name, or by an alias or a data stream when `reach`
    /// says so. A pattern for `every` index reaches none by an alias.
    fn reached_by(&self, pattern: &str, every: bool, reach: Reach) -> bool {
        self.shown_to(pattern)
            || self.state_shown_to(pattern)
                && (!every
                    && reach >= Reach::Aliases
                    && self.aliases.keys().any(|name| glob_matches(pattern, name))
                    || reach == Reach::Streams
                        && self
                            .stream()
                            .is_some_and(|name| glob_matches(pattern, name)))
    }

    /// Whether a wildcard of `expr` asks for closed indices and reaches this one.
    pub(crate) fn asked_for_closed(&self, expr: &str) -> bool {
        self.closed
            && expr.split(',').any(|part| {
                States::of(part).is_some_and(|states| states.closed)
                    && self.reached_by(part, is_every(expr), Reach::Streams)
            })
    }
}

/// Whether `expr` is nothing but a wildcard for every index.
fn is_every(expr: &str) -> bool {
    expr == "_all" || !expr.is_empty() && expr.chars().all(|c| c == '*')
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

impl Catalog {
    /// `expr` for a request that leaves closed indices out: without the names of closed ones, and with wildcards that
    /// do not reach them. `None` when nothing is left.
    #[must_use]
    pub fn without_closed(&self, expr: &str) -> Option<String> {
        let indices = self.lock();
        let is_open = |name: &String| indices.get(name).is_some_and(|meta| !meta.closed);
        let kept: Vec<String> = expr
            .split(',')
            .filter_map(|part| match States::of(part) {
                Some(states) => Some(
                    States {
                        closed: false,
                        ..states
                    }
                    .mark(part),
                ),
                None if is_glob(part) => Some(part.to_owned()),
                None => resolve_in(&indices, part, Reach::Streams)
                    .map_or(true, |names| names.iter().any(is_open))
                    .then(|| part.to_owned()),
            })
            .collect();
        (!kept.is_empty()).then(|| kept.join(","))
    }
}

/// Refuses `expr` when one of its wildcards reaches no state (`expand_wildcards=none`), for a request that needs an
/// index to apply to.
///
/// # Errors
///
/// `index_not_found_exception` for that wildcard.
pub fn refuse_stateless(expr: &str) -> Result<(), IndexError> {
    let stateless = |part: &&str| {
        States::of(part).is_some_and(|states| !states.include(true) && !states.include(false))
    };
    match expr.split(',').find(stateless) {
        Some(part) => Err(IndexError::not_found(&as_sent(part))),
        None => Ok(()),
    }
}

/// [`Catalog::resolve`] over `indices`, for callers that already hold the lock.
pub(crate) fn resolve_in(
    indices: &Indices,
    expr: &str,
    reach: Reach,
) -> Result<Vec<String>, IndexError> {
    let aliases = reach >= Reach::Aliases;
    let every = is_every(expr);
    let mut names = BTreeSet::new();
    let is_list = expr.contains(',');
    for part in expr.split(',') {
        if is_list && part.starts_with('_') {
            return Err(IndexError::invalid_name(part, "must not start with '_'"));
        }
        if is_glob(part) {
            let reached = indices
                .values()
                .filter(|meta| meta.reached_by(part, every, reach));
            names.extend(reached.map(|meta| meta.name.clone()));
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
