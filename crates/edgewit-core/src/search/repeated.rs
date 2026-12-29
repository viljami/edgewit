//! OpenSearch's request cache (ADR 0466): what a shard found for a request that shows no hits is kept, and a request
//! like it gets the same answer until the shard has other documents to show.
//!
//! Two requests are alike when the whole text of them is, which is compared itself, not by a hash. What
//! was found stays with the segments, the mappings and the settings that it was found with.
//! <https://docs.opensearch.org/3.10/search-plugins/caching/request-cache/>

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use self::shelf::{Kept, States};
use super::{
    collect::Collected,
    expensive, limits,
    one_shard::{Plan, ShardAggs, collect_target},
    profile::Profile,
    query_string,
    request::{Paging, SearchRequest},
};
use crate::{aggs, breaker, catalog::IndexMeta, date_math, error::IndexError, shard::Shard, stop};

pub mod shelf;

/// The index setting that turns it on.
const SETTING: &str = "index.requests.cache.enable";

/// Whether the node keeps anything (`indices.requests.cache.enabled`).
static ENABLED: AtomicBool = AtomicBool::new(true);
/// A request that asks for more hits is not kept unless it says so (`indices.requests.cache.maximum_cacheable_size`).
static MOST_HITS: AtomicU64 = AtomicU64::new(0);

/// Sets whether the node keeps answers, and of requests for how many hits.
pub fn set(enabled: bool, most_hits: u64) {
    ENABLED.store(enabled, Ordering::Relaxed);
    MOST_HITS.store(most_hits, Ordering::Relaxed);
    if !enabled {
        shelf::clear();
    }
}

type Found = (Collected, Option<ShardAggs>);

/// What the shard finds for `request`, as [`collect_target`], or what it found before for one like it.
///
/// # Errors
///
/// Those of the search.
pub(super) fn collect(
    (meta, shard): (&IndexMeta, &Shard),
    request: &SearchRequest,
    aggs: Option<&[aggs::Agg]>,
    plan: &Plan<'_>,
) -> Result<Found, IndexError> {
    let search = || collect_target(meta, shard, request, aggs, plan);
    if !is_kept(request, meta, plan) {
        return search();
    }
    found_before((meta, shard), &text(request, meta, aggs, plan), search)
}

/// How many documents `search` counts for `query`, or did for one like it.
///
/// # Errors
///
/// Those of `search`.
pub(super) fn count(
    (meta, shard): (&IndexMeta, &Shard),
    query: &super::query::Query,
    search: impl FnOnce() -> Result<u64, IndexError>,
) -> Result<u64, IndexError> {
    if !is_open(meta, None, 0) {
        return search();
    }
    let text = format!("count {query:?} {:?}", names(meta));
    let counted = found_before((meta, shard), &text, || {
        let total = search()?;
        let counted = Collected {
            total,
            ..Collected::default()
        };
        Ok((counted, None))
    });
    Ok(counted?.0.total)
}

fn found_before(
    (meta, shard): (&IndexMeta, &Shard),
    text: &str,
    search: impl FnOnce() -> Result<Found, IndexError>,
) -> Result<Found, IndexError> {
    let mappings = shard.mappings();
    if *mappings != meta.mappings {
        return search();
    }
    let place = shelf::Place {
        text: format!(
            "{} {:?} {text}",
            shard.answers.settings(&meta.settings),
            limits_of_node()
        ),
        segments: shard.searcher().generation().segments().clone(),
        mappings,
    };
    if let Some(found) = shard.answers.get(&place).and_then(|kept| read(&kept)) {
        return Ok(found);
    }
    let (found, is_dated) = date_math::watching(search);
    let found = found?;
    // An answer that depends on the time, or that was cut short, is right only once. One that a refresh came into belongs
    // to neither.
    let is_still = || *shard.searcher().generation().segments() == place.segments;
    if !is_dated
        && !stop::now()
        && is_still()
        && let Some(kept) = write(&found)
    {
        shard.answers.keep(place, kept);
    }
    Ok(found)
}

/// Whether what a shard finds for `request` may be kept.
fn is_kept(request: &SearchRequest, meta: &IndexMeta, plan: &Plan<'_>) -> bool {
    // The words of one shard are those that it counts itself.
    let is_whole = plan.peers.searchers.len() < 2
        && request.statistics.is_none()
        && request.hybrid.is_none()
        && request.paging == Paging::Search
        && request.profile == Profile::No;
    is_whole && is_open(meta, request.kept, request.size)
}

/// Whether the index `meta` keeps answers with `hits` hits, when the request `asks` for it, or against it, or says nothing. What a
/// user with restricted roles sees is never kept.
fn is_open(meta: &IndexMeta, asks: Option<bool>, hits: u64) -> bool {
    let is_restricted = meta.shown_fields.is_some()
        || meta.masked_fields.is_some()
        || meta.shown_documents.is_some();
    if !ENABLED.load(Ordering::Relaxed) || is_restricted {
        return false;
    }
    asks.unwrap_or_else(|| {
        let setting = meta.settings.without_effect.get(SETTING);
        setting.is_none_or(|set| set != "false") && hits <= MOST_HITS.load(Ordering::Relaxed)
    })
}

/// What the cluster's settings refuse in a query, which an answer from before would pass by.
fn limits_of_node() -> impl std::fmt::Debug {
    (
        limits::max_clauses(),
        expensive::are_allowed(),
        query_string::size::node(),
    )
}

/// What the names in a query may stand for.
fn names(meta: &IndexMeta) -> (&str, Vec<&String>) {
    (&meta.name, meta.aliases.keys().collect())
}

/// The whole `request`, and what a shard is told beside it. Some of it, such as the fields to show, only has limits there.
fn text(
    request: &SearchRequest,
    meta: &IndexMeta,
    aggs: Option<&[aggs::Agg]>,
    plan: &Plan<'_>,
) -> String {
    let place = (
        plan.keep,
        plan.scoring,
        plan.target,
        plan.place,
        plan.is_alone,
    );
    format!("{request:?} {aggs:?} {place:?} {:?}", names(meta))
}

/// What is kept of `found`; none when a part of it cannot be.
fn write((collected, aggs): &Found) -> Option<Kept> {
    if collected.legs.is_some() {
        return None;
    }
    let states = match aggs {
        Some((plans, states)) => Some(States {
            plans: plans.clone(),
            states: postcard::to_allocvec(states).ok()?,
        }),
        None => None,
    };
    Some(Kept {
        hits: collected.hits.clone(),
        total: collected.total,
        max_score: collected.max_score,
        stopped: collected.stopped,
        states,
    })
}

/// What `kept` says was found, which counts towards the memory of the search.
fn read(kept: &Arc<Kept>) -> Option<Found> {
    let aggs = match &kept.states {
        Some(of) => {
            breaker::grew(of.states.len());
            let states = postcard::from_bytes(&of.states).ok()?;
            Some((of.plans.clone(), states))
        }
        None => None,
    };
    let collected = Collected {
        hits: kept.hits.clone(),
        total: kept.total,
        max_score: kept.max_score,
        stopped: kept.stopped,
        legs: None,
    };
    Some((collected, aggs))
}

#[cfg(test)]
mod tests;
