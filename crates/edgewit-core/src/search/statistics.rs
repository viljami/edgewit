//! `dfs_query_then_fetch` over the nodes of a cluster (ADR 0213): what the text of a search scores with, noted while
//! its queries are compiled on one node's shards, added up over the nodes, and then what each of them scores with.

use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

use serde::{Deserialize, Serialize};
use tantivy::{Searcher, Term};

use super::{Target, clauses, now, request::SearchRequest};
use crate::{error::IndexError, search::compile::Context, stop};

/// What a query looks up to score with.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Key {
    /// The documents that hold a term.
    Term(Term),
    /// The documents with text in a field, and their tokens.
    Text(String),
    /// The documents with a keyword in a field, and their keywords.
    Keyword(String),
    /// The documents with a value in a `boolean` field, the different values they hold, and the documents with this one.
    Flag(String, bool),
    /// The documents.
    Documents,
    /// How often the documents hold a term. Last, because nodes send each other keys by their place here.
    Occurrences(Term),
}

/// What a [`Key`] counts, in the order it names them; 0 for the rest.
pub type Counts = [u64; 3];

/// The counts by what they count.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Statistics(BTreeMap<Key, Counts>);

impl Statistics {
    /// Adds what another node counted.
    pub fn add(&mut self, other: Self) {
        for (key, counts) in other.0 {
            let sum = self.0.entry(key).or_default();
            *sum = added(*sum, counts);
        }
    }
}

/// Each count of `one` and `other` added.
fn added(one: Counts, other: Counts) -> Counts {
    std::array::from_fn(|at| one[at] + other[at])
}

/// The shards whose counts score text together. The default is the searched shard alone.
#[derive(Clone, Copy, Default)]
pub struct Peers<'a> {
    /// The shards on this node.
    pub searchers: &'a [Searcher],
    /// The counts of every node, which come before those of `searchers`.
    pub every_node: Option<&'a Statistics>,
    /// Where the counts of `searchers` are noted.
    pub noted: Option<&'a Mutex<Statistics>>,
}

impl<'a> Peers<'a> {
    /// What scores text for `request`: the counts of every node, or those of `searchers`, from [`searchers`].
    pub(super) fn of(request: &'a SearchRequest, searchers: &'a [Searcher]) -> Self {
        Self {
            searchers,
            every_node: request.statistics.as_deref(),
            noted: None,
        }
    }
}

/// The shards of `targets` when `request` scores text with all of them, else none.
pub(super) fn searchers(targets: &[Target], request: &SearchRequest) -> Vec<Searcher> {
    let shards = targets.iter().filter(|_| request.dfs);
    shards.map(|(_, shard)| shard.searcher()).collect()
}

impl Context<'_> {
    /// What `key` counts, each shard as `count` reads it: on this shard, or with `dfs_query_then_fetch` on every shard.
    ///
    /// # Errors
    ///
    /// Those of `count`.
    pub(super) fn counted<E>(
        &self,
        key: impl FnOnce() -> Key,
        count: impl Fn(&Searcher) -> Result<Counts, E>,
    ) -> Result<Counts, E> {
        let sum = || {
            let own = std::slice::from_ref(self.searcher);
            let peers = self.peers.searchers;
            let shards = if peers.is_empty() { own } else { peers };
            shards
                .iter()
                .try_fold([0; 3], |sum, searcher| Ok(added(sum, count(searcher)?)))
        };
        if self.peers.every_node.is_none() && self.peers.noted.is_none() {
            return sum();
        }
        let key = key();
        if let Some(known) = self.peers.every_node.and_then(|all| all.0.get(&key)) {
            return Ok(*known);
        }
        let counts = sum()?;
        if let Some(noted) = self.peers.noted {
            let mut noted = noted.lock().unwrap_or_else(PoisonError::into_inner);
            noted.0.insert(key, counts);
        }
        Ok(counts)
    }
}

/// What `request` scores text with on `targets`, this node's shards.
///
/// # Errors
///
/// Those of its queries.
pub fn of(targets: &[Target], request: &SearchRequest) -> Result<Statistics, IndexError> {
    let noted = Mutex::default();
    let searchers: Vec<Searcher> = targets.iter().map(|(_, shard)| shard.searcher()).collect();
    let now = now();
    let compiled = stop::within(request.timeout, || {
        for ((meta, shard), searcher) in targets.iter().zip(&searchers) {
            if stop::now() {
                break;
            }
            let ctx = Context {
                peers: Peers {
                    searchers: &searchers,
                    every_node: None,
                    noted: Some(&noted),
                },
                ..Context::of((meta, shard), searcher, now)
            };
            let again = request.rescore.iter().map(|rescore| &rescore.query);
            for query in std::iter::once(&request.query).chain(again) {
                clauses::compile(query, &ctx).map_err(|err| err.on_shard(&meta.name))?;
            }
        }
        Ok::<_, IndexError>(())
    });
    compiled.0?;
    Ok(noted.into_inner().unwrap_or_else(PoisonError::into_inner))
}

#[cfg(test)]
mod tests;
