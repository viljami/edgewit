//! The statistics groups of a shard's searches: a search names some in `stats`, and `_stats` shows how many searches
//! named each (ADR 0255).

use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use crate::catalog::glob_matches;

/// How many groups a shard counts: a name in every search may not fill the memory.
pub const MOST: usize = 1000;

/// The searches of one group.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Group {
    pub query_total: u64,
    pub query_time: Duration,
    pub fetch_total: u64,
    pub fetch_time: Duration,
}

/// What each group's searches took.
#[derive(Debug, Default)]
pub struct Groups(Mutex<BTreeMap<String, Group>>);

impl Groups {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Group>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a search that names `names` and took `took`: a name given twice counts twice.
    pub fn count(&self, names: &[String], took: Duration) {
        self.each(names, |group| {
            group.query_total += 1;
            group.query_time += took;
        });
    }

    /// Counts the reading of the hits of such a search.
    pub fn fetched(&self, names: &[String], took: Duration) {
        self.each(names, |group| {
            group.fetch_total += 1;
            group.fetch_time += took;
        });
    }

    fn each(&self, names: &[String], add: impl Fn(&mut Group)) {
        if names.is_empty() {
            return;
        }
        let mut groups = self.lock();
        for name in names {
            if groups.len() >= MOST && !groups.contains_key(name) {
                continue;
            }
            add(groups.entry(name.clone()).or_default());
        }
    }

    /// The groups that `asked` names: a comma list of names and `*` patterns, or `_all`.
    #[must_use]
    pub fn named(&self, asked: &str) -> BTreeMap<String, Group> {
        if asked.is_empty() {
            return BTreeMap::new();
        }
        // In a list, `_all` is a name like any other.
        let matches = |pattern, name: &str| {
            pattern == name || pattern != "_all" && glob_matches(pattern, name)
        };
        let is_named =
            |name: &str| asked == "_all" || asked.split(',').any(|pattern| matches(pattern, name));
        let groups = self.lock();
        let named = groups.iter().filter(|(name, _)| is_named(name));
        named.map(|(name, group)| (name.clone(), *group)).collect()
    }
}

#[cfg(test)]
mod tests;
