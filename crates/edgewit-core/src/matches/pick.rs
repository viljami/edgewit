//! Which matches `_delete_by_query`, `_update_by_query` and `_reindex` take when their search says more than a query
//! (ADR 0479): the first ones of its `sort` up to `max_docs`, those of its `slice`, `min_score` or `post_filter`, or
//! as many as each shard finds before `terminate_after`. OpenSearch reads them with a scroll.
//!
//! In a cluster each data node takes the matches of its own shards. So the coordinating node first asks each what it
//! would take ([`first`]), and then tells each how many of them belong to the whole request ([`shares`]).

use std::{cmp::Ordering, sync::Arc};

use serde::{Deserialize, Serialize};
use tantivy::DocAddress;

use super::Matches;
use crate::{
    breaker::Charge,
    error::IndexError,
    search::{
        self, Filters, Target,
        collect::Hit,
        one_shard::{Plan, collect_target},
        pinned,
        request::{SearchRequest, SortSpec},
        sort::{Key, Order, SortField},
        statistics::Peers,
    },
    stop,
};

/// What a scroll of `request` reads in `targets`, through the `filters` of the user and the aliases.
#[derive(Clone, Copy)]
pub struct Pick<'a> {
    pub targets: &'a [Target],
    pub request: &'a SearchRequest,
    pub filters: &'a Filters,
}

/// Whether `request` takes every match, in whatever order.
#[must_use]
pub fn takes_all(request: &SearchRequest) -> bool {
    let narrow = &request.narrow;
    request.sort.is_empty()
        && request.slice.is_none()
        && request.timeout.is_none()
        && narrow.post_filter.is_none()
        && narrow.min_score.is_none()
        && narrow.terminate_after.is_none()
}

impl Pick<'_> {
    /// The first `limit` matches over all targets, by target, and whether the search's `timeout` ended first.
    ///
    /// # Errors
    ///
    /// Those of the search.
    pub fn matches(&self, limit: u64) -> Result<(Vec<Matches>, bool), IndexError> {
        let (picked, late) = stop::within(self.request.timeout, || {
            pinned::holding(self.targets, || {
                let mut found = vec![Vec::new(); self.targets.len()];
                for hit in self.hits(limit)?.0 {
                    found[hit.target].push(hit.address);
                }
                let matches = self.targets.iter().zip(found);
                Ok(matches
                    .map(|((_, shard), mut found): (_, Vec<DocAddress>)| {
                        found.sort_unstable();
                        Matches {
                            searcher: shard.searcher(),
                            fields: shard.schema_fields(),
                            found,
                        }
                    })
                    .collect())
            })
        });
        picked.map(|matches| (matches, late))
    }

    /// The first `limit` hits over all targets, in order, and what orders them.
    fn hits(&self, limit: u64) -> Result<(Vec<Hit>, Vec<Order>), IndexError> {
        let mut request = self.request.clone();
        request.filters.clone_from(self.filters);
        // The pages of a scroll have no window.
        (request.from, request.size) = (0, 0);
        request.track_total_hits = None;
        request.aggs = None;
        let is_sorted = !request.sort.is_empty() && limit < u64::MAX;
        let stored = [SortSpec::new("_doc", false)];
        let charge = Arc::new(Charge::new());
        let now = search::now();
        let (mut hits, mut orders) = (Vec::new(), Vec::new());
        for (target, (meta, shard)) in self.targets.iter().enumerate() {
            if stop::now() {
                break;
            }
            let on_shard = |err: IndexError| err.on_shard(&meta.name);
            // Also when all are taken, so the order does not matter: a sort that cannot be is refused.
            let mut fields = SortField::resolve(&request.sort, meta).map_err(on_shard)?;
            if !is_sorted {
                fields = SortField::resolve(&stored, meta).map_err(on_shard)?;
            }
            let documents = shard.searcher().num_docs();
            let plan = Plan {
                fields: &fields,
                keep: usize::try_from(limit.min(documents)).unwrap_or(usize::MAX),
                scoring: fields.iter().any(|field| field.spec.field == "_score"),
                now,
                target,
                place: target,
                peers: Peers::default(),
                is_alone: false,
                charge: &charge,
                clocks: None,
            };
            let (collected, _) =
                collect_target(meta, shard, &request, None, &plan).map_err(on_shard)?;
            hits.extend(collected.hits);
            orders = fields.iter().map(SortField::order).collect();
        }
        hits.sort_by(|a, b| {
            compare(&orders, &a.keys, &b.keys)
                .then(a.target.cmp(&b.target))
                .then(a.global.cmp(&b.global))
        });
        hits.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
        Ok((hits, orders))
    }

    /// What a node takes of its shards when it may take `limit` matches.
    ///
    /// # Errors
    ///
    /// Those of the search.
    pub fn first(&self, limit: u64) -> Result<First, IndexError> {
        if takes_all(self.request) {
            let mut first = First::default();
            for target in self.targets {
                let left = limit - first.total;
                first.total +=
                    Matches::of(target, &self.request.query, self.filters, left)?.total();
            }
            return Ok(first);
        }
        let (picked, timed_out) = stop::within(self.request.timeout, || {
            pinned::holding(self.targets, || self.hits(limit))
        });
        let (hits, orders) = picked?;
        let is_sorted = !self.request.sort.is_empty();
        Ok(First {
            total: hits.len() as u64,
            keys: is_sorted.then(|| hits.into_iter().map(|hit| hit.keys).collect()),
            orders,
            timed_out,
        })
    }
}

/// The matches of a request, one target after the other.
pub struct Reads<'a> {
    pick: Pick<'a>,
    /// How many may still be read.
    left: u64,
    /// Those of the targets to come, when they were found all at once.
    picked: Option<std::vec::IntoIter<Matches>>,
    at: usize,
}

impl<'a> Reads<'a> {
    /// The first `limit` matches of `pick`; `None` when its `timeout` ended before they were found.
    ///
    /// # Errors
    ///
    /// Those of the search.
    pub fn new(pick: Pick<'a>, limit: u64) -> Result<Option<Self>, IndexError> {
        let picked = if limit == 0 || takes_all(pick.request) {
            None
        } else {
            let (picked, late) = pick.matches(limit)?;
            if late {
                return Ok(None);
            }
            Some(picked.into_iter())
        };
        Ok(Some(Self {
            pick,
            left: limit,
            picked,
            at: 0,
        }))
    }
}

impl Iterator for Reads<'_> {
    type Item = Result<Matches, IndexError>;

    /// The matches in the next target; `None` past the last one, or once `max_docs` are read.
    fn next(&mut self) -> Option<Self::Item> {
        let target = self.pick.targets.get(self.at)?;
        if self.left == 0 {
            return None;
        }
        self.at += 1;
        let query = &self.pick.request.query;
        let matches = match &mut self.picked {
            Some(picked) => Ok(picked.next()?),
            None => target
                .1
                .counters
                .pass(|| Matches::of(target, query, self.pick.filters, self.left)),
        };
        self.left -= matches.as_ref().map_or(0, Matches::total);
        Some(matches)
    }
}

/// What one node would take ([`Pick::first`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct First {
    pub total: u64,
    /// The sort values of each match, when the request has a sort.
    pub keys: Option<Vec<Vec<Key>>>,
    pub orders: Vec<Order>,
    /// The `timeout` ended before all were found.
    pub timed_out: bool,
}

/// How many of the matches that each node would take belong to the first `limit` of all.
#[must_use]
pub fn shares(nodes: &[First], limit: u64) -> Vec<u64> {
    if nodes.iter().all(|node| node.keys.is_none()) {
        let mut left = limit;
        let share = |node: &First| {
            let share = node.total.min(left);
            left -= share;
            share
        };
        return nodes.iter().map(share).collect();
    }
    let orders = nodes.iter().find(|node| !node.orders.is_empty());
    let orders = orders.map_or(&[][..], |node| &node.orders);
    let keys = nodes.iter().enumerate().flat_map(|(at, node)| {
        let keys = node.keys.iter().flatten();
        keys.map(move |keys| (at, keys))
    });
    let mut keys: Vec<(usize, &Vec<Key>)> = keys.collect();
    // Stable: of equal ones a node's first stay first.
    keys.sort_by(|(_, a), (_, b)| compare(orders, a, b));
    let mut shares = vec![0; nodes.len()];
    for (at, _) in keys
        .into_iter()
        .take(usize::try_from(limit).unwrap_or(usize::MAX))
    {
        shares[at] += 1;
    }
    shares
}

fn compare(orders: &[Order], a: &[Key], b: &[Key]) -> Ordering {
    let keys = orders.iter().zip(a.iter().zip(b));
    let mut keys = keys.map(|(order, (a, b))| order.compare(a, b));
    keys.find(|ordering| ordering.is_ne())
        .unwrap_or(Ordering::Equal)
}

#[cfg(test)]
mod tests;
