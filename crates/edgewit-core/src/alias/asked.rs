//! The alias names that a lookup asks for: a comma list of names and wildcards, and exclusions of them (ADR 0360).

use std::collections::BTreeSet;

use crate::catalog::glob_matches;

/// Whether `names` asks for `alias`: the last part that matches it decides. Unlike in an index expression, `-` always
/// excludes.
pub fn asks_for<'a>(names: impl IntoIterator<Item = &'a str>, alias: &str) -> bool {
    names
        .into_iter()
        .fold(false, |asked, part| match part.strip_prefix('-') {
            Some(excluded) => asked && !glob_matches(excluded, alias),
            None => asked || glob_matches(part, alias),
        })
}

/// The names of `names` that are not among the `found` aliases, sorted. A name that a later exclusion takes out is not
/// missed, nor is an exclusion after a wildcard.
#[must_use]
pub fn missing(names: &str, found: &BTreeSet<&str>) -> BTreeSet<String> {
    let parts: Vec<&str> = names.split(',').collect();
    let is_glob = |part: &str| part.contains('*');
    let first_glob = parts.iter().position(|part| is_glob(part));
    let first_glob = first_glob.unwrap_or(parts.len());
    let excluded = |at: usize| {
        let after = parts.iter().skip(first_glob.max(at + 1));
        after
            .filter_map(|part| part.strip_prefix('-'))
            .any(|part| glob_matches(part, parts[at]))
    };
    let names_one = |at: usize, part: &str| {
        part != "_all" && !is_glob(part) && (at < first_glob || !part.starts_with('-'))
    };
    let missed = parts
        .iter()
        .enumerate()
        .filter(|(at, part)| names_one(*at, part) && !excluded(*at) && !found.contains(**part));
    missed.map(|(_, part)| (*part).to_owned()).collect()
}

#[cfg(test)]
mod tests;
