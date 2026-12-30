//! A search split over the nodes of a cluster (ADR 0022). Each node runs the query phase on its own shards
//! ([`shard_phase`]): every shard keeps its best `from + size` hits, already rendered, its count and best score, and
//! its aggregation states. The coordinating node puts all shards' partials in the order a single node searches its
//! shards (index name, then shard number) and reduces them as [`super::search`] does ([`reduce`]), so hits, totals
//! and aggregations come out the same as if every shard were on one node.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tantivy::DocAddress;

use super::{
    Plan, SearchResult, Target, aliased, annotate,
    collect::{Hit, best},
    derived,
    hybrid::{
        fused::{Found, fuse, higher},
        gathered::Legs,
    },
    nested::inner_hits,
    now,
    profile::{self, Profile},
    render_hit::{Showing, render_hit},
    repeated,
    request::SearchRequest,
    sort::{Key, SortField, score_value},
    sort_specs,
    statistics::{self, Peers},
    suggest,
};
use crate::{
    aggs::{self, Reduction, state::State},
    breaker::{self, Charge},
    catalog::IndexMeta,
    error::IndexError,
    shard::Shard,
    slow_log::searches::Times,
    stop,
};

pub mod matched;

pub use matched::Matched;

/// One shard's part of a search.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShardPartial {
    pub index: String,
    pub shard: u32,
    pub total: Matched,
    pub max_score: Option<f32>,
    pub hits: Vec<PartialHit>,
    /// The aggregation states, when the request has aggregations, and then what the shard suggests.
    pub aggs: Option<Vec<State>>,
}

impl ShardPartial {
    /// A shard the search had no time left to read.
    pub(super) fn unread(meta: &IndexMeta, shard: &Shard) -> Self {
        Self {
            index: meta.name.clone(),
            shard: shard.number(),
            total: Matched::default(),
            max_score: None,
            hits: Vec::new(),
            aggs: None,
        }
    }
}

/// A hit as its shard ranked and rendered it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartialHit {
    pub keys: Vec<Key>,
    pub score: f32,
    /// Its doc id across its shard, the last tie-breaker.
    pub global: u64,
    /// The hit as the response shows it, as JSON text.
    pub rendered: String,
}

/// Whether `request` has a `top_hits` aggregation, which searches again per bucket. A search in one
/// cluster runs it across its nodes; a point in time search in a cluster and a search across clusters refuse it.
#[must_use]
pub fn needs_one_node(request: &SearchRequest) -> bool {
    request
        .aggs
        .as_deref()
        .is_some_and(aggs::top_hits::has_deferred)
}

/// The query phase of `request` on `targets`, this node's shards, and whether it stopped at its `timeout`.
///
/// # Errors
///
/// Those of [`super::search`].
pub fn shard_phase(
    targets: &[Target],
    request: &SearchRequest,
) -> Result<(Vec<ShardPartial>, bool), IndexError> {
    let places: Vec<usize> = (0..targets.len()).collect();
    timed(targets, request, |targets| {
        placed(targets, &places, request)
    })
}

/// The query phase of `request` on `targets`, each at its place in `places` among every shard the search reads,
/// which `_shard_doc` sorts by: a scroll or point in time over the nodes of a cluster numbers the shards of every
/// node. Also whether it stopped at its `timeout`.
///
/// # Errors
///
/// Those of [`super::search`].
pub fn placed_phase(
    targets: &[Target],
    places: &[usize],
    request: &SearchRequest,
) -> Result<(Vec<ShardPartial>, bool), IndexError> {
    timed(targets, request, |targets| placed(targets, places, request))
}

/// Runs a query `phase` of `request` for at most its `timeout`, with one searcher for each shard of `targets`.
fn timed(
    targets: &[Target],
    request: &SearchRequest,
    phase: impl FnOnce(&[Target]) -> Result<Vec<ShardPartial>, IndexError>,
) -> Result<(Vec<ShardPartial>, bool), IndexError> {
    let targets = &*derived::given_to(targets, request)?;
    let (partials, late) = stop::within(request.timeout, || {
        super::pinned::holding(targets, || {
            let mut partials = phase(targets)?;
            if let Some(suggest) = &request.suggest {
                for (target, partial) in partials.iter_mut().enumerate().take(targets.len()) {
                    let (entries, completed) =
                        suggest::on_shard(suggest, (targets, target), request)?;
                    let states = partial.aggs.get_or_insert_default();
                    states.push(State::Suggested(entries));
                    if !completed.is_empty() {
                        states.push(State::Completed(completed));
                    }
                }
            }
            if request.profile == Profile::Shown {
                for (target, partial) in partials.iter_mut().enumerate().take(targets.len()) {
                    let profiled = profile::on_shard(targets, target, request)?;
                    let states = partial.aggs.get_or_insert_default();
                    states.push(State::Profiled(profiled.to_string()));
                }
            }
            stop::check()?;
            Ok::<_, IndexError>(partials)
        })
    });
    Ok((partials?, late))
}

/// What the shards' parts took: each has it last, where [`timed`] put it.
fn profiled(partials: &mut [ShardPartial], request: &SearchRequest) -> Option<Vec<Value>> {
    let states = partials
        .iter_mut()
        .filter_map(|partial| partial.aggs.as_mut());
    let shards = states.filter_map(|states| {
        match states.pop_if(|state| matches!(state, State::Profiled(_))) {
            Some(State::Profiled(profiled)) => serde_json::from_str(&profiled).ok(),
            _ => None,
        }
    });
    let shards: Vec<Value> = shards.collect();
    (request.profile == Profile::Shown && !shards.is_empty()).then_some(shards)
}

/// What `request` asks to suggest: each shard has it last among its states, where [`timed`] put it.
fn suggested(
    partials: &mut [ShardPartial],
    request: &SearchRequest,
) -> Result<Option<Map<String, Value>>, IndexError> {
    let Some(suggest) = &request.suggest else {
        return Ok(None);
    };
    let states = partials
        .iter_mut()
        .filter_map(|partial| partial.aggs.as_mut());
    let shards = states.filter_map(|states| {
        let completed = match states.pop_if(|state| matches!(state, State::Completed(_))) {
            Some(State::Completed(completed)) => completed,
            _ => Vec::new(),
        };
        match states.pop_if(|state| matches!(state, State::Suggested(_))) {
            Some(State::Suggested(entries)) => Some((entries, completed)),
            _ => None,
        }
    });
    let shards = shards.collect();
    suggest::reduce(suggest, shards)
}

/// [`placed_phase`], each shard read through one searcher.
fn placed(
    targets: &[Target],
    places: &[usize],
    request: &SearchRequest,
) -> Result<Vec<ShardPartial>, IndexError> {
    let charge = Arc::new(Charge::new());
    let now = now();
    let window = request.from.saturating_add(request.size);
    let first = targets.first().map_or("", |(meta, _)| meta.name.as_str());
    let specs = sort_specs(first, request)?;
    super::fetch_fields::stored::check(first, request)?;
    super::collapse::check(first, request)?;
    let keep = usize::try_from(window).unwrap_or(usize::MAX);
    let field_sorted = !request.sort.is_empty() && !specs.iter().any(|spec| spec.field == "_score");
    let scoring = !field_sorted || request.track_scores;
    let engine_aggs = request.aggs.as_deref().map(aggs::top_hits::strip);
    let searchers = statistics::searchers(targets, request);
    let mut showing = Showing::of(request);
    let mut times = Times::new(targets, request);
    let mut partials = Vec::with_capacity(targets.len());
    for (target, (meta, shard)) in targets.iter().enumerate() {
        if target > 0 && stop::now() {
            partials.push(ShardPartial::unread(meta, shard));
            continue;
        }
        let fields = SortField::resolve(&specs, meta).map_err(|err| err.on_shard(&meta.name))?;
        let plan = Plan {
            fields: &fields,
            keep,
            scoring,
            now,
            target,
            place: places.get(target).copied().unwrap_or(target),
            peers: Peers::of(request, &searchers),
            is_alone: false,
            charge: &charge,
            clocks: None,
        };
        let ((collected, shard_aggs), took) = suggest::counted(request, shard, || {
            repeated::collect((meta, shard), request, engine_aggs.as_deref(), &plan)
        })
        .map_err(|err| err.on_shard(&meta.name))?;
        times.searched(took, collected.total);
        let fetching = std::time::Instant::now();
        let mut hits = collected.hits;
        let legs = collected.legs;
        // Of a `hybrid` the shard cannot say which hits are the best.
        if legs.is_none() {
            best(&fields, &mut hits, keep);
        }
        let mut shown = hits
            .iter()
            .map(|hit| render_hit(targets, request, &fields, hit, field_sorted, &mut showing))
            .collect::<Result<Vec<_>, IndexError>>()?;
        inner_hits::add(targets, request, &hits, now, &mut shown)?;
        annotate::add(targets, request, &hits, now, &mut shown)?;
        let took = fetching.elapsed();
        shard.counters.fetch(&request.stats, 1, 1, took);
        times.fetched(took, hits.iter().map(|hit| hit.target));
        let hits = hits
            .iter()
            .zip(shown)
            .map(|(hit, shown)| {
                let rendered = shown.to_string();
                breaker::grew(rendered.len());
                charge
                    .check("hits")
                    .map_err(|err| err.on_shard(&meta.name))?;
                Ok(PartialHit {
                    keys: hit.keys.clone(),
                    score: hit.score,
                    global: hit.global,
                    rendered,
                })
            })
            .collect::<Result<Vec<_>, IndexError>>()?;
        partials.push(ShardPartial {
            index: meta.name.clone(),
            shard: shard.number(),
            total: Matched {
                count: collected.total,
                stopped: collected.stopped,
            },
            max_score: collected.max_score,
            hits,
            aggs: with_legs(shard_aggs.map(|(_, states)| states), legs),
        });
    }
    Ok(partials)
}

/// Reduces the partials of every searched shard into the search's result. `metas` holds each searched index by
/// name, for its mappings. It has the time a late search gets to show what it found.
///
/// # Errors
///
/// Those of [`super::search`] that only the whole search can find.
pub fn reduce(
    mut partials: Vec<ShardPartial>,
    metas: &BTreeMap<String, IndexMeta>,
    request: &SearchRequest,
) -> Result<SearchResult, IndexError> {
    partials.sort_by(|a, b| a.index.cmp(&b.index).then(a.shard.cmp(&b.shard)));
    let profile = profiled(&mut partials, request);
    let (result, timed_out) = stop::showing(request.timeout, || reduced(partials, metas, request));
    let mut result = result.map_err(IndexError::at_reduce)?;
    let mappings = metas.values().map(|meta| &meta.mappings);
    super::typed_keys::name(&mut result, request, &mappings);
    Ok(SearchResult {
        profile,
        timed_out,
        ..result
    })
}

/// `states` with the `legs` of a `hybrid` after them.
fn with_legs(states: Option<Vec<State>>, legs: Option<Legs>) -> Option<Vec<State>> {
    let Some(legs) = legs else {
        return states;
    };
    let mut states = states.unwrap_or_default();
    states.push(State::Legs(legs));
    Some(states)
}

/// What each query of a `hybrid` kept on each shard, where [`with_legs`] put it.
fn legs_of(partials: &mut [ShardPartial]) -> Vec<Legs> {
    let take = |partial: &mut ShardPartial| {
        let states = partial.aggs.as_mut()?;
        match states.pop_if(|state| matches!(state, State::Legs(_))) {
            Some(State::Legs(legs)) => Some(legs),
            _ => None,
        }
    };
    let legs = partials
        .iter_mut()
        .map(|partial| take(partial).unwrap_or_default());
    legs.collect()
}

/// Leaves the first of the sorted `hits`, as each was `rendered`, for each value of `field`.
fn keep_best(hits: &mut Vec<Hit>, rendered: &HashMap<(usize, u64), String>, field: &str) {
    let mut seen = std::collections::HashSet::new();
    hits.retain(|hit| {
        let text = rendered
            .get(&(hit.target, hit.global))
            .map_or("", String::as_str);
        let value: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        seen.insert(value["fields"][field].to_string())
    });
}

/// What `aggs` of `request` read in the index of `meta`.
fn plans_of(
    aggs: &[aggs::Agg],
    meta: &IndexMeta,
    request: &SearchRequest,
) -> Result<Vec<aggs::plan::Plan>, IndexError> {
    let meta = &*derived::given_in(meta, request)?;
    let aggs = &*aliased::aggs(aggs, meta);
    let mut plans = aggs::plan::resolve(aggs, &meta.mappings, None)?;
    aggs::scripted::join(aggs, &mut plans, meta);
    Ok(plans)
}

fn reduced(
    mut partials: Vec<ShardPartial>,
    metas: &BTreeMap<String, IndexMeta>,
    request: &SearchRequest,
) -> Result<SearchResult, IndexError> {
    let charge = Charge::new();
    let suggest = suggested(&mut partials, request)?;
    let legs = legs_of(&mut partials);
    let window = request.from.saturating_add(request.size);
    let first = partials
        .first()
        .map_or("", |partial| partial.index.as_str());
    let specs = sort_specs(first, request)?;
    let keep = usize::try_from(window).unwrap_or(usize::MAX);
    let field_sorted = !request.sort.is_empty() && !specs.iter().any(|spec| spec.field == "_score");
    let scoring = !field_sorted || request.track_scores;
    let engine_aggs = request.aggs.as_deref().map(aggs::top_hits::strip);
    let mut aggregated = engine_aggs.as_deref().map(Reduction::new);
    let mut fields = Vec::new();
    let mut hits = Vec::new();
    let mut rendered: HashMap<(usize, u64), String> = HashMap::new();
    let (mut total, mut stopped, mut max_score) = (0, false, None);
    for (target, partial) in partials.iter_mut().enumerate() {
        let meta = metas
            .get(&partial.index)
            .ok_or_else(|| IndexError::not_found(&partial.index))?;
        fields = SortField::resolve(&specs, meta).map_err(|err| err.on_shard(&meta.name))?;
        if let (Some(reduction), Some(states), Some(aggs)) =
            (&mut aggregated, partial.aggs.take(), engine_aggs.as_deref())
        {
            reduction.add(plans_of(aggs, meta, request)?, states, &charge)?;
        }
        total += partial.total.count;
        stopped |= partial.total.stopped;
        max_score = higher(max_score, partial.max_score);
        for hit in std::mem::take(&mut partial.hits) {
            rendered.insert((target, hit.global), hit.rendered);
            hits.push(Hit {
                keys: hit.keys,
                score: hit.score,
                address: DocAddress::new(0, 0),
                global: hit.global,
                target,
                rescored: 0,
                group: None,
            });
        }
    }
    let found = Found { total, max_score };
    let (Found { total, max_score }, parts) = fuse(request, &mut hits, legs, found)?;
    match &request.collapse {
        Some(collapse) => {
            best(&fields, &mut hits, usize::MAX);
            keep_best(&mut hits, &rendered, &collapse.field);
            hits.truncate(keep);
        }
        None => best(&fields, &mut hits, keep),
    }
    let page = hits
        .into_iter()
        .skip(usize::try_from(request.from).unwrap_or(usize::MAX))
        .map(|hit| {
            let text = rendered
                .remove(&(hit.target, hit.global))
                .unwrap_or_default();
            let mut shown: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            if request.hybrid.is_some() && scoring {
                shown["_score"] = score_value(hit.score);
            }
            let score = scoring.then_some(hit.score);
            parts.explain((hit.target, hit.global), score, &mut shown);
            shown
        })
        .collect();
    let finished = aggregated.map(|reduction| reduction.finish(&charge));
    let (mut aggregations, plans) = finished.transpose()?.unzip();
    if let (Some(rendered), Some(aggs)) = (&mut aggregations, &request.aggs) {
        let first = partials
            .first()
            .map_or("", |partial| partial.index.as_str());
        aggs::composite::collapse(aggs, rendered).map_err(|err| err.on_shard(first))?;
        charge.check("composite")?;
        aggs::limit::check(aggs, rendered)?;
        // Pipelines run last: with a `top_hits` once its searches are done.
        if !aggs::top_hits::has_deferred(aggs) {
            let scripts = metas.values().next().map(|meta| meta.scripts.clone());
            aggs::pipeline::run(
                (aggs, &plans.unwrap_or_default()),
                rendered,
                &scripts.unwrap_or_default(),
            )?;
        }
    }
    Ok(SearchResult {
        total: request.shown_total(total),
        max_score: max_score
            .filter(|_| request.shows_max_score())
            .map(score_value),
        hits: page,
        shards: partials.len(),
        aggregations,
        suggest,
        profile: None,
        timed_out: false,
        terminated_early: request.terminated_early(stopped),
    })
}
