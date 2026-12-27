//! Index expressions: which indices a comma list of names, aliases and wildcards reaches, hidden ones included
//! (`index.hidden` and `expand_wildcards`, ADR 0110).

use std::collections::BTreeSet;

use super::{
    Catalog, IndexMeta, Indices, States, as_sent, glob_matches, parts, states::reaches_hidden,
};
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
            && (!self.settings.hidden() || shows_hidden(pattern, &self.name))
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
                    && self
                        .aliases
                        .iter()
                        .any(|(name, alias)| alias.shown_to(name, pattern))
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

/// Whether the wildcard `pattern` shows `name` when that is hidden: when both start with a dot, or when the pattern says
/// so.
pub(crate) fn shows_hidden(pattern: &str, name: &str) -> bool {
    pattern.starts_with('.') && name.starts_with('.')
        || match States::of(pattern) {
            Some(states) => states.hidden,
            None => reaches_hidden(pattern),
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
    /// `expr` without the names of nothing, for a request that passes over them; `None` when nothing is left.
    #[must_use]
    pub fn known(&self, expr: &str) -> Option<String> {
        let indices = self.lock();
        let known: Vec<String> = parts(expr)
            .filter(|part| is_glob(part.text) || exists(&indices, part.text, Reach::Streams))
            .map(|part| part.to_string())
            .collect();
        (!known.is_empty()).then(|| known.join(","))
    }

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
    let every = is_every(expr);
    let is_list = expr.contains(',');
    // Aliases and data streams under their own names until the end: an exclusion that reaches their indices leaves them.
    let mut names = BTreeSet::new();
    for part in parts(expr) {
        let text = part.text;
        if is_list && !part.excluded && text.starts_with('_') {
            return Err(IndexError::invalid_name(text, "must not start with '_'"));
        }
        if is_glob(text) {
            let reached = indices
                .values()
                .filter(|meta| meta.reached_by(text, every, reach))
                .map(|meta| meta.name.as_str());
            if part.excluded {
                for name in reached {
                    names.remove(name);
                }
            } else {
                names.extend(reached);
            }
        } else if !exists(indices, text, reach) {
            return Err(IndexError::not_found(text));
        } else if part.excluded {
            names.remove(text);
        } else {
            names.insert(text);
        }
    }
    let concrete: BTreeSet<String> = names
        .into_iter()
        .flat_map(|name| members(indices, name))
        .collect();
    Ok(concrete.into_iter().collect())
}

/// Whether `name` is an index, or an alias or a data stream that `reach` includes.
fn exists(indices: &Indices, name: &str, reach: Reach) -> bool {
    indices.contains_key(name)
        || reach >= Reach::Aliases && alias::exists(indices, name)
        || reach == Reach::Streams && data_stream::exists(indices, name)
}

/// The indices that `name` stands for: itself, or the members of an alias or a data stream.
fn members(indices: &Indices, name: &str) -> Vec<String> {
    if indices.contains_key(name) {
        return vec![name.to_owned()];
    }
    let of_alias = alias::members(indices, name);
    let members = if of_alias.is_empty() {
        data_stream::members(indices, name)
    } else {
        of_alias
    };
    members.into_iter().map(|meta| meta.name.clone()).collect()
}

#[cfg(test)]
mod tests;
