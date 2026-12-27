//! The aliases of a data stream itself (ADR 0159): each of its backing indices has them, and the next one gets them.
//! An alias that a template gives a backing index stays that index's own, as in OpenSearch.

use std::collections::BTreeSet;

use super::{exists, members, write_index};
use crate::{
    alias::Alias,
    catalog::{IndexMeta, Indices, Part, Reach, States, glob_matches, parts, resolve_in},
    error::IndexError,
};

/// The release that brought them.
pub const SINCE: (u64, u64) = (8, 1);

impl IndexMeta {
    /// Whether `name` is an alias of the data stream this is a backing index of.
    #[must_use]
    pub fn has_stream_alias(&self, name: &str) -> bool {
        self.data_stream
            .as_ref()
            .is_some_and(|backing| backing.aliases.contains_key(name))
    }

    /// Gives this backing index the alias `name` of its stream.
    fn give(&mut self, name: &str, alias: &Alias) {
        if let Some(backing) = &mut self.data_stream {
            backing.aliases.insert(name.to_owned(), alias.clone());
            self.aliases.insert(name.to_owned(), alias.clone());
        }
    }

    /// Gives this backing index every alias its stream has.
    pub(crate) fn give_all(&mut self) {
        if let Some(backing) = &self.data_stream {
            self.aliases.extend(backing.aliases.clone());
        }
    }

    /// Takes the aliases of its stream that `taken` picks from this backing index. Whether there was one.
    fn take(&mut self, taken: impl Fn(&str) -> bool) -> bool {
        let Some(backing) = &mut self.data_stream else {
            return false;
        };
        let before = backing.aliases.len();
        backing.aliases.retain(|name, _| {
            let goes = taken(name);
            if goes {
                self.aliases.remove(name);
            }
            !goes
        });
        backing.aliases.len() != before
    }
}

/// What the targets of an alias action name.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Targets {
    pub indices: BTreeSet<String>,
    /// Named as they are.
    pub streams: BTreeSet<String>,
    /// Matched by a wildcard.
    pub matched: BTreeSet<String>,
    /// The first wildcard that matches nothing.
    pub unmatched: Option<String>,
}

/// The [`targets`] of an action on aliases. As in OpenSearch, its wildcards reach open indices only.
///
/// # Errors
///
/// Those of [`targets`].
pub(crate) fn of_action(indices: &Indices, expr: &str) -> Result<Targets, IndexError> {
    targets(indices, &States::OPEN.mark(expr))
}

/// The indices and the data streams that `expr`, a comma list, names for a request about their aliases.
///
/// # Errors
///
/// `index_not_found_exception` for the first name that is neither, nor an alias, nor a wildcard.
pub(crate) fn targets(indices: &Indices, expr: &str) -> Result<Targets, IndexError> {
    let mut found = Targets::default();
    let is_stream =
        |part: &Part<'_>| !indices.contains_key(part.text) && exists(indices, part.text);
    let others: Vec<String> = parts(expr)
        .filter(|part| !is_stream(part))
        .map(|part| part.to_string())
        .collect();
    // The whole list, for the errors of a list.
    if !others.is_empty() {
        resolve_in(indices, &others.join(","), Reach::Aliases)?;
    }
    // An alias stands for its indices at the end: an exclusion that reaches them leaves them.
    let mut aliases = BTreeSet::new();
    for whole in parts(expr) {
        let Part {
            text: part,
            excluded,
        } = whole;
        let glob = part == "_all" || part.contains('*');
        if excluded && !glob {
            found.indices.remove(part);
            found.streams.remove(part);
            found.matched.remove(part);
            aliases.remove(part);
            continue;
        }
        if is_stream(&whole) {
            found.streams.insert(part.to_owned());
            continue;
        }
        if !glob {
            if indices.contains_key(part) {
                found.indices.insert(part.to_owned());
            } else {
                aliases.insert(part);
            }
            continue;
        }
        let reached = resolve_in(indices, part, Reach::Aliases)?;
        let mut reached: BTreeSet<String> = reached.into_iter().collect();
        reached.retain(|name| !only_by_stream(&indices[name], part));
        let shown = indices.values().filter(|meta| meta.state_shown_to(part));
        let names = shown.filter_map(IndexMeta::stream);
        let names = names.filter(|name| part == "_all" || glob_matches(part, name));
        let matched: BTreeSet<String> = names.map(str::to_owned).collect();
        if reached.is_empty() && matched.is_empty() {
            found.unmatched.get_or_insert_with(|| part.to_owned());
        }
        if excluded {
            found.indices.retain(|name| !reached.contains(name));
            found.matched.retain(|name| !matched.contains(name));
        } else {
            found.indices.extend(reached);
            found.matched.extend(matched);
        }
    }
    for alias in aliases {
        found
            .indices
            .extend(resolve_in(indices, alias, Reach::Aliases)?);
    }
    Ok(found)
}

/// Whether the wildcard `glob` reaches the backing index `meta` through nothing but an alias of its stream: that alias
/// stands for the stream, not for this index.
fn only_by_stream(meta: &IndexMeta, glob: &str) -> bool {
    let own = |name: &String| glob_matches(glob, name) && !meta.has_stream_alias(name);
    meta.stream().is_some() && !meta.shown_to(glob) && !meta.aliases.keys().any(own)
}

/// The indices whose aliases `GET /{expr}/_alias` shows: a data stream is one of the names only when it has aliases, as
/// OpenSearch knows no aliases of streams.
///
/// # Errors
///
/// `index_not_found_exception` for the first missing name.
pub(crate) fn shown(indices: &Indices, expr: &str) -> Result<Vec<String>, IndexError> {
    let mut found = targets(indices, expr)?;
    let bare = |stream: &&String| {
        let newest = write_index(indices, stream).and_then(|meta| meta.data_stream.as_ref());
        newest.is_none_or(|backing| backing.aliases.is_empty())
    };
    if let Some(missing) = found.streams.iter().find(bare) {
        return Err(IndexError::not_found(missing));
    }
    found.matched.retain(|stream| !bare(&stream));
    for stream in found.streams.iter().chain(&found.matched) {
        let members = members(indices, stream).into_iter();
        found.indices.extend(members.map(|meta| meta.name.clone()));
    }
    Ok(found.indices.into_iter().collect())
}

/// The names of the backing indices of `streams`.
pub(crate) fn backing(indices: &Indices, streams: &BTreeSet<String>) -> Vec<String> {
    let members = streams.iter().flat_map(|stream| members(indices, stream));
    members.map(|meta| meta.name.clone()).collect()
}

/// Gives every one of the `streams` the alias `name`.
///
/// # Errors
///
/// `illegal_argument_exception` for one with a routing: the documents of a stream have none.
pub(crate) fn add(
    indices: &mut Indices,
    streams: &BTreeSet<String>,
    name: &str,
    alias: &Alias,
) -> Result<(), IndexError> {
    if !streams.is_empty() && alias.is_routed() {
        return Err(IndexError::illegal_argument(format!(
            "alias [{name}] of the data streams [{}] cannot have a routing",
            streams.iter().cloned().collect::<Vec<_>>().join(", ")
        )));
    }
    for index in backing(indices, streams) {
        if let Some(meta) = indices.get_mut(&index) {
            meta.give(name, alias);
        }
    }
    Ok(())
}

/// Takes the aliases `taken` picks from the `streams`. Whether one had any.
pub(crate) fn remove(
    indices: &mut Indices,
    streams: &BTreeSet<String>,
    taken: impl Fn(&str) -> bool,
) -> bool {
    let mut removed = false;
    for index in backing(indices, streams) {
        if let Some(meta) = indices.get_mut(&index) {
            removed |= meta.take(&taken);
        }
    }
    removed
}

/// Gives `next` the aliases that its stream has now.
pub(crate) fn hand_on(indices: &Indices, next: &mut IndexMeta) {
    let newest = next
        .stream()
        .and_then(|stream| write_index(indices, stream));
    let aliases = newest.and_then(|meta| Some(meta.data_stream.as_ref()?.aliases.clone()));
    if let (Some(backing), Some(aliases)) = (&mut next.data_stream, aliases) {
        backing.aliases = aliases;
        next.give_all();
    }
}

#[cfg(test)]
mod tests;
