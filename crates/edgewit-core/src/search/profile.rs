//! `profile`: what each part of a search took on each shard, in OpenSearch's form (ADR 0183).
//!
//! The answer comes from the search as it always runs. Beside it each shard runs the search once more with a clock on
//! its parts, and then its query alone with a clock on each clause.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/#the-profile-object>

use std::{sync::Arc, time::Instant};

use serde_json::{Value, json};
use tantivy::{DocSet, TERMINATED, query::EnableScoring};

use super::{
    Target, annotate,
    collect::best,
    compile::Context,
    filtered,
    nested::inner_hits,
    now,
    one_shard::{Plan, collect_target},
    query::Query,
    render_hit::{Showing, render_hit},
    request::{SearchRequest, flag},
    sort::SortField,
    sort_specs,
    statistics::{self, Peers},
};
use crate::{
    aggs::{self, clocks::Clocks as AggClocks},
    breaker::Charge,
    error::IndexError,
    json_tree::Field,
    stop::{self, Pace},
};
use clocks::{Clocks, nanos};

mod clauses;
pub mod clocks;
mod timed;

pub use clauses::{Clauses, class};

/// `profile` of a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    No,
    Shown,
}

impl Profile {
    /// # Errors
    ///
    /// OpenSearch's for a value that is no boolean.
    pub fn parse(field: &Field) -> Result<Self, IndexError> {
        Ok(if flag(field)? { Self::Shown } else { Self::No })
    }
}

/// The `shards` of `profile`, when `request` has it.
///
/// # Errors
///
/// Those of the search.
pub fn all(targets: &[Target], request: &SearchRequest) -> Result<Option<Vec<Value>>, IndexError> {
    let each = (0..targets.len()).map(|target| on_shard(targets, target, request));
    (request.profile == Profile::Shown && !targets.is_empty())
        .then(|| each.collect())
        .transpose()
}

/// What `request` takes on the shard `target` of `targets`.
///
/// # Errors
///
/// Those of the search.
pub fn on_shard(
    targets: &[Target],
    target: usize,
    request: &SearchRequest,
) -> Result<Value, IndexError> {
    let (meta, shard) = &targets[target];
    let id = format!("[edgewit][{}][{}]", meta.name, shard.number());
    let parts = Parts {
        targets,
        target,
        request,
        now: now(),
    };
    let timed = parts.run().map_err(|err| err.on_shard(&meta.name))?;
    let (query, rewrite_time) = parts.clauses().map_err(|err| err.on_shard(&meta.name))?;
    Ok(json!({
        "id": id,
        "inbound_network_time_in_millis": 0,
        "outbound_network_time_in_millis": 0,
        "searches": [{
            "query": query,
            "rewrite_time": rewrite_time,
            "collector": [timed.collector],
        }],
        "aggregations": timed.aggregations,
        "fetch": timed.fetch,
    }))
}

struct Parts<'a> {
    targets: &'a [Target],
    target: usize,
    request: &'a SearchRequest,
    now: i64,
}

/// The parts of the search itself.
struct Run {
    collector: Value,
    aggregations: Vec<Value>,
    fetch: Vec<Value>,
}

impl Parts<'_> {
    /// The search on the shard as it always runs, but for the aggregations, which share no work.
    fn run(&self) -> Result<Run, IndexError> {
        let (targets, request) = (self.targets, self.request);
        let (meta, shard) = &targets[self.target];
        let specs = sort_specs(&meta.name, request)?;
        let fields = SortField::resolve(&specs, meta)?;
        let by_field = !request.sort.is_empty() && !specs.iter().any(|spec| spec.field == "_score");
        let size = |count: u64| usize::try_from(count).unwrap_or(usize::MAX);
        let keep = size(request.from.saturating_add(request.size));
        let aggs = request.aggs.as_deref().map(aggs::top_hits::strip);
        let clocks = Arc::new(AggClocks::of(aggs.as_deref().unwrap_or_default()));
        let searchers = statistics::searchers(self.targets, self.request);
        let plan = Plan {
            fields: &fields,
            keep,
            scoring: !by_field || request.track_scores,
            now: self.now,
            target: self.target,
            place: self.target,
            peers: Peers::of(self.request, &searchers),
            is_alone: false,
            charge: &Arc::new(Charge::new()),
            clocks: Some(&clocks),
        };
        let started = Instant::now();
        let (collected, _) = collect_target(meta, shard, request, aggs.as_deref(), &plan)?;
        let collecting = nanos(started.elapsed());

        let mut hits = collected.hits;
        best(&fields, &mut hits, keep);
        hits.drain(..size(request.from).min(hits.len()));
        let fetching = Clocks::<1>::default();
        let started = Instant::now();
        let mut showing = Showing::of(request);
        let mut shown = hits
            .iter()
            .map(|hit| render_hit(targets, request, &fields, hit, by_field, &mut showing))
            .collect::<Result<Vec<_>, _>>()?;
        inner_hits::add(targets, request, &hits, self.now, &mut shown)?;
        annotate::add(targets, request, &hits, self.now, &mut shown)?;
        let count = u64::try_from(hits.len()).unwrap_or(u64::MAX);
        fetching.add(0, started.elapsed(), count);
        let fetched = || fetching.shown(("fetch", "fetch"), ["process"], &[]).into();
        Ok(Run {
            collector: collector(request, collecting, aggs.as_deref().zip(Some(&*clocks))),
            aggregations: clocks.shown(aggs.as_deref().unwrap_or_default(), &meta.mappings),
            fetch: (!hits.is_empty()).then(fetched).into_iter().collect(),
        })
    }

    /// The clauses of the query, and the nanoseconds it takes to build it without a clock on each.
    fn clauses(&self) -> Result<(Vec<Value>, u64), IndexError> {
        let (request, narrow) = (self.request, &self.request.narrow);
        let (meta, shard) = &self.targets[self.target];
        let searcher = shard.searcher();
        let searchers = statistics::searchers(self.targets, self.request);
        let clauses = Clauses::default();
        let plain = Context {
            peers: Peers::of(self.request, &searchers),
            ..Context::of((meta, shard), &searcher, self.now)
        };
        let boosted = narrow.boosted(&request.query, &meta.name)?;
        let query = filtered(&boosted, &request.filters, &meta.name);
        let started = Instant::now();
        super::compile::compile(&query, &plain)?;
        let rewrite = nanos(started.elapsed());
        let timed = Context {
            profile: Some(&clauses),
            ..plain
        };
        let fields = SortField::resolve(&request.sort, meta)?;
        self.matches(&query, &timed, fields.iter().any(SortField::needs_score))
            .map_err(|err| IndexError::from(std::io::Error::other(err)))??;
        Ok((clauses.shown(), rewrite))
    }

    /// Finds every match of `query` that the search would look at.
    fn matches(
        &self,
        query: &Query,
        ctx: &Context<'_>,
        sorts_by_score: bool,
    ) -> tantivy::Result<Result<(), IndexError>> {
        let (request, narrow) = (self.request, &self.request.narrow);
        let unscored = EnableScoring::disabled_from_searcher(ctx.searcher);
        let filter = narrow.post_filter.as_ref();
        let filter = match filter.map(|filter| super::compile::compile(filter, ctx)) {
            Some(Err(err)) => return Ok(Err(err)),
            Some(Ok(filter)) => Some(filter.weight(unscored)?),
            None => None,
        };
        let query = match super::compile::compile(query, ctx) {
            Ok(query) => query,
            Err(err) => return Ok(Err(err)),
        };
        let by_score = request.sort.is_empty() && request.size > 0 || sorts_by_score;
        let scoring = by_score || request.track_scores || narrow.min_score.is_some();
        let weight = query.weight(if scoring {
            EnableScoring::enabled_from_searcher(ctx.searcher)
        } else {
            unscored
        })?;
        let mut left = narrow.terminate_after.unwrap_or(u64::MAX);
        for reader in ctx.searcher.segment_readers() {
            let mut pace = Pace::default();
            let mut scorer = weight.scorer(reader, 1.0)?;
            let mut filter = filter
                .as_ref()
                .map(|filter| filter.scorer(reader, 1.0))
                .transpose()?;
            let mut doc = scorer.doc();
            while doc != TERMINATED && left > 0 && !pace.late() {
                let enough = !scoring || {
                    let score = scorer.score();
                    narrow.min_score.is_none_or(|least| score >= least)
                };
                let kept = filter.as_mut().is_none_or(|filter| {
                    enough && (filter.doc() == doc || filter.doc() < doc && filter.seek(doc) == doc)
                });
                left -= u64::from(enough && kept);
                doc = scorer.advance();
            }
        }
        Ok(stop::check())
    }
}

/// The collectors of the search, under the names they have in OpenSearch. The outermost took `spent` nanoseconds,
/// which has the search for the matches in it.
fn collector(
    request: &SearchRequest,
    spent: u64,
    aggs: Option<(&[aggs::Agg], &AggClocks)>,
) -> Value {
    let (name, reason) = if request.size == 0 {
        ("EarlyTerminatingCollector", "search_count")
    } else if request.sort.is_empty() {
        ("TopScoreDocCollector", "search_top_hits")
    } else {
        ("SimpleFieldCollector", "search_top_hits")
    };
    let hits = |spent: u64| json!({"name": name, "reason": reason, "time_in_nanos": spent});
    let Some((aggs, clocks)) = aggs else {
        return hits(spent);
    };
    let names = aggs.iter().filter(|agg| !agg.is_internal());
    let names: Vec<&str> = names.map(|agg| agg.name.as_str()).collect();
    let aggregating = clocks.total().min(spent);
    json!({
        "name": "MultiCollector",
        "reason": "search_multi",
        "time_in_nanos": spent,
        "children": [
            hits(spent - aggregating),
            {
                "name": format!("MultiBucketCollector: [{}]", names.join(", ")),
                "reason": "aggregation",
                "time_in_nanos": aggregating,
            },
        ],
    })
}

#[cfg(test)]
mod tests;
