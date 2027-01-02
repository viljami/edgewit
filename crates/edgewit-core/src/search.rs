//! `_search` and `_count` over one or more indices (spec §5, ADR 0008). Each shard of each index (ADR 0019) collects
//! its hits by the sort; they are merged across shards and indices, and paged with `from` and `size`. Search sees what the last
//! refresh committed (D6).

pub mod agentic;
pub(crate) mod aliased;
pub mod among;
pub mod annotate;
pub mod bm25;
pub mod boolean;
pub mod boosting;
pub mod by_word;
pub mod can_match;
pub mod clauses;
pub mod collapse;
pub mod collect;
pub mod column;
mod combined_fields;
pub mod common_terms;
pub mod compile;
pub mod constant_score;
mod covering;
pub mod cross_fields;
pub mod derived;
pub mod describe;
pub mod dis_max;
pub mod distance_feature;
pub mod exists;
pub mod expensive;
pub mod explain;
mod ext;
pub mod fetch_fields;
mod finish;
pub mod full_text;
pub mod function_score;
pub mod fuzzy;
mod gathered;
pub mod generative;
pub mod geo_query;
pub mod given;
pub mod heap;
pub mod highlight;
pub mod hit_count;
pub mod hybrid;
pub mod in_bitmap;
pub mod intervals;
pub mod knn;
pub mod limits;
pub mod ltr;
pub mod lucene_regex;
pub mod match_none;
pub mod metadata;
pub mod minimum;
pub mod more_like_this;
pub mod multi_match;
pub mod named;
pub mod narrow;
pub mod nested;
pub mod neural;
pub mod neural_sparse;
mod normalized;
pub(crate) mod one_shard;
pub mod outside;
mod pairs;
pub(crate) mod params;
pub mod partial;
pub mod percolate;
pub mod phrase_prefix;
pub mod pinned;
pub mod places;
pub mod profile;
pub mod query;
pub mod query_string;
pub mod ranges;
pub mod rank_feature;
pub mod refused;
pub mod related;
pub(crate) mod uncreated;
pub(crate) mod unmapped;
mod unreadable;

mod render_hit;
pub mod repeated;
pub mod request;
pub mod rescore;
pub mod rewrite;
pub mod runs;
pub(crate) mod sample;
pub(crate) mod script_fields;
pub mod script_query;
pub mod script_score;
pub mod scripted;
pub mod shape_query;
pub mod showing;
pub mod simple_query_string;
pub mod slice;
pub mod sloppy;
pub mod sort;
pub mod source;
pub mod span_query;
pub mod spans;
pub mod stacked;
pub mod statistics;
pub mod suggest;
pub mod template_query;
pub mod term_pattern;
pub mod terms_lookup;
pub mod text;
pub mod typed_keys;
pub mod ubi;
pub mod validate;
pub mod wrapper;

use std::{
    borrow::Cow,
    collections::BTreeMap,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Map, Value};

pub use self::hit_count::{count, count_filtered};

use self::{
    collect::{Hit, best},
    finish::finish,
    hybrid::fused::{Found, fuse, higher},
    nested::inner_hits,
    one_shard::Plan,
    query::Query,
    render_hit::{Showing, render_hit},
    request::{SearchRequest, SortSpec},
    sort::{SortField, score_value},
    statistics::Peers,
};
use crate::{
    aggs::{self, Reduction},
    breaker::{self, Charge},
    catalog::IndexMeta,
    error::{ErrorKind, IndexError},
    shard::Shard,
    slow_log::searches::Times,
    stop,
};

/// The index and shard a search runs on.
pub type Target = (IndexMeta, Arc<Shard>);

/// The alias filters of a search, by index name (T-147): an index named here sees only what its filter matches.
pub type Filters = BTreeMap<String, Query>;

/// `query` as it runs on `index`: with the index's alias filter, if it has one, as a non-scoring clause.
#[must_use]
pub fn filtered<'a>(query: &'a Query, filters: &Filters, index: &str) -> Cow<'a, Query> {
    match filters.get(index) {
        Some(filter) => Cow::Owned(Query::Bool(query::Bool {
            must: vec![query.clone()],
            filter: vec![filter.clone()],
            boost: 1.0,
            ..query::Bool::default()
        })),
        None => Cow::Borrowed(query),
    }
}

/// A search's result, ready to render.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SearchResult {
    /// Exact up to `track_total_hits`; `None` when the request asked for no total.
    pub total: Option<(u64, bool)>,
    pub max_score: Option<Value>,
    pub hits: Vec<Value>,
    pub shards: usize,
    /// The `aggregations` object, when the request asked for any.
    pub aggregations: Option<Map<String, Value>>,
    /// The `suggest` object, when the request asked for any suggestion.
    pub suggest: Option<Map<String, Value>>,
    /// What each shard's part took, when the request has `profile`.
    pub profile: Option<Vec<Value>>,
    /// Whether the search stopped at its `timeout` with what it had found (ADR 0115).
    pub timed_out: bool,
    /// Whether a shard stopped at `terminate_after`; `None` when the answer does not say.
    pub terminated_early: Option<bool>,
}

/// Epoch milliseconds now, for date math.
#[must_use]
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

/// Runs `request` on `targets`, sorted by index name.
///
/// # Errors
///
/// OpenSearch's `search_phase_execution_exception` wrapping a shard's failure: a value a field cannot hold, an
/// unmapped sort field, a result window over 10 000, or a `search_after` that does not fit the sort.
pub fn search(targets: &[Target], request: &SearchRequest) -> Result<SearchResult, IndexError> {
    let targets = &*derived::given_to(targets, request)?;
    let (result, timed_out) = stop::within(request.timeout, || {
        pinned::holding(targets, || {
            let found = search_pinned(targets, request)?;
            let suggest = suggested(targets, request)?;
            let profile = profile::all(targets, request)?;
            stop::check()?;
            Ok(SearchResult {
                suggest,
                profile,
                ..found
            })
        })
    });
    let mut result = result.map_err(IndexError::at_reduce)?;
    let mappings = targets.iter().map(|(meta, _)| &meta.mappings);
    typed_keys::name(&mut result, request, &mappings);
    Ok(SearchResult {
        timed_out,
        ..result
    })
}

/// What `targets` suggest, when `request` asks for it.
fn suggested(
    targets: &[Target],
    request: &SearchRequest,
) -> Result<Option<Map<String, Value>>, IndexError> {
    let Some(suggest) = &request.suggest else {
        return Ok(None);
    };
    let shards = (0..targets.len())
        .map(|target| suggest::on_shard(suggest, (targets, target), request))
        .collect::<Result<_, _>>()?;
    suggest::reduce(suggest, shards)
}

fn search_pinned(targets: &[Target], request: &SearchRequest) -> Result<SearchResult, IndexError> {
    let charge = Arc::new(Charge::new());
    let now = now();
    let window = request.from.saturating_add(request.size);
    let first = targets.first().map_or("", |(meta, _)| meta.name.as_str());
    let specs = sort_specs(first, request)?;
    fetch_fields::stored::check(first, request)?;
    collapse::check(first, request)?;
    let keep = usize::try_from(window).unwrap_or(usize::MAX);
    let field_sorted = !request.sort.is_empty() && !specs.iter().any(|spec| spec.field == "_score");
    let scoring = !field_sorted || request.track_scores;
    let mut hits = Vec::new();
    let (mut total, mut stopped) = (0, false);
    let mut max_score = None;
    let mut legs = Vec::new();
    // How each target sorts: one may hold a field as an address or a `float` where another does not.
    let mut sorts: Vec<Vec<SortField>> = Vec::with_capacity(targets.len());
    // `top_hits` runs after the buckets are known (T-153); the engine gets the rest.
    let engine_aggs = request.aggs.as_deref().map(aggs::top_hits::strip);
    let mut aggregated = engine_aggs.as_deref().map(Reduction::new);
    let searchers = statistics::searchers(targets, request);
    let mut times = Times::new(targets, request);
    for (target, (meta, shard)) in targets.iter().enumerate() {
        // The first shard always says how the values show, however late the search is.
        if target > 0 && stop::now() {
            break;
        }
        let fields = SortField::resolve(&specs, meta).map_err(|err| err.on_shard(&meta.name))?;
        let plan = Plan {
            fields: &fields,
            keep,
            scoring,
            now,
            target,
            place: target,
            peers: Peers::of(request, &searchers),
            is_alone: targets.len() == 1
                && !aggs::merges_buckets(engine_aggs.as_deref().unwrap_or_default()),
            charge: &charge,
            clocks: None,
        };
        let before = charge.held();
        let ((collected, shard_aggs), took) = suggest::counted(request, shard, || {
            repeated::collect((meta, shard), request, engine_aggs.as_deref(), &plan)
        })
        .map_err(|err| err.on_shard(&meta.name))?;
        times.searched(took, collected.total);
        if let (Some(reduction), Some((plans, states))) = (&mut aggregated, shard_aggs) {
            if targets.len() == 1 {
                reduction.only(plans, states);
            } else {
                // The shard's states are let go of as the reduction takes them in.
                charge.release(charge.held() - before);
                reduction
                    .add(plans, states, &charge)
                    .map_err(|err| err.on_shard(&meta.name))?;
            }
        }
        total += collected.total;
        stopped |= collected.stopped;
        max_score = higher(max_score, collected.max_score);
        hits.extend(collected.hits);
        legs.extend(collected.legs);
        sorts.push(fields);
    }
    let found = Found { total, max_score };
    let (Found { total, max_score }, parts) = fuse(request, &mut hits, legs, found)?;
    best(sorts.first().map_or(&[], Vec::as_slice), &mut hits, keep);
    let page: Vec<Hit> = hits
        .into_iter()
        .skip(usize::try_from(request.from).unwrap_or(usize::MAX))
        .collect();
    let fetching = std::time::Instant::now();
    let mut showing = Showing::of(request);
    let mut rendered = page
        .iter()
        .map(|hit| {
            let fields = &sorts[hit.target];
            let shown = render_hit(targets, request, fields, hit, field_sorted, &mut showing)?;
            breaker::grew(breaker::size_sent(&shown));
            charge.check("hits")?;
            Ok(shown)
        })
        .collect::<Result<Vec<_>, IndexError>>()?;
    inner_hits::add(targets, request, &page, now, &mut rendered)?;
    annotate::add(targets, request, &page, now, &mut rendered)?;
    parts.explain_all(&page, scoring, &mut rendered);
    collapse::add_groups(targets, request, &mut rendered)?;
    let took = fetching.elapsed();
    count_fetches(targets, &request.stats, &page, took);
    times.fetched(took, page.iter().map(|hit| hit.target));
    charge.check("inner_hits")?;
    Ok(SearchResult {
        total: request.shown_total(total),
        max_score: max_score
            .filter(|_| request.shows_max_score())
            .map(score_value),
        hits: rendered,
        shards: targets.len(),
        aggregations: finish(targets, request, aggregated, &charge)?,
        suggest: None,
        profile: None,
        timed_out: false,
        terminated_early: request.terminated_early(stopped),
    })
}

/// Counts the reading of `page` in `took` at each of `targets` that had some of it, and at the only one also when there
/// was none, as OpenSearch does.
fn count_fetches(targets: &[Target], groups: &[String], page: &[Hit], took: std::time::Duration) {
    for (target, (_, shard)) in targets.iter().enumerate() {
        let hits = page.iter().filter(|hit| hit.target == target).count();
        if hits > 0 || targets.len() == 1 {
            shard.counters.fetch(groups, hits, page.len(), took);
        }
    }
}

/// The sort of the request, `_score` descending when it has none, after checking `search_after`
/// as OpenSearch does.
fn sort_specs(first: &str, request: &SearchRequest) -> Result<Vec<SortSpec>, IndexError> {
    if request.search_after.is_some() && request.from > 0 {
        let why = "`from` parameter must be set to 0 when `search_after` is used.";
        return Err(IndexError::of(ErrorKind::SearchException, why).on_shard(first));
    }
    if request.search_after.is_some() && request::is_default(&request.sort) {
        let why = "Sort must contain at least one field.";
        return Err(IndexError::illegal_argument(why).on_shard(first));
    }
    let specs = if request.sort.is_empty() {
        vec![SortSpec::new("_score", true)]
    } else {
        request.sort.clone()
    };
    if let Some(after) = &request.search_after
        && after.len() != specs.len()
    {
        return Err(IndexError::illegal_argument(format!(
            "search_after has {} value(s) but sort has {}.",
            after.len(),
            specs.len()
        ))
        .on_shard(first));
    }
    Ok(specs)
}

#[cfg(test)]
pub(crate) mod tests;
