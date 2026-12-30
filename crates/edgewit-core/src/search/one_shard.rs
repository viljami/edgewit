//! The query phase on one shard: its matches collected by the sort, counted, and aggregated.

use std::sync::Arc;

use tantivy::Searcher;

use super::{
    aliased, boolean, clauses,
    collapse::groups::Groups,
    collect::{
        Collected, Scores, TopHits,
        gate::{Gate, is_counted},
    },
    compile::{Compiled, Context},
    filtered, hit_count, hybrid, limits,
    nested::{candidates, inner_hits},
    query::Query,
    request::SearchRequest,
    rescore, slice,
    sort::{Documents, Key, SortField, pick},
    statistics::Peers,
    unmapped,
};
use crate::{
    aggs::{
        self,
        finish::{Shard as Finishing, finish},
        state::State,
    },
    breaker::Charge,
    catalog::IndexMeta,
    error::IndexError,
    kept_order,
    shard::Shard,
    stop,
    store::schema,
};

/// How one shard's hits are collected.
#[derive(Clone, Copy)]
pub(crate) struct Plan<'a> {
    pub fields: &'a [SortField],
    pub keep: usize,
    pub scoring: bool,
    pub now: i64,
    pub target: usize,
    /// The shard's place for `_shard_doc` ([`collect::TopHits::place`]).
    pub place: usize,
    pub peers: Peers<'a>,
    /// Whether the buckets of the shard become the answer as they are.
    pub is_alone: bool,
    /// What the whole search keeps in memory.
    pub charge: &'a Arc<Charge>,
    /// With `profile`, what times each aggregation.
    pub clocks: Option<&'a Arc<aggs::clocks::Clocks>>,
}

/// One shard's aggregation plans and states.
pub(crate) type ShardAggs = (Vec<aggs::plan::Plan>, Vec<State>);

/// What is known of the scores that `query` gives, compiled from `of`.
fn scores(query: &dyn tantivy::query::Query, (of, ctx): (&Query, &Context<'_>)) -> Scores {
    if boolean::constant_score(query) {
        Scores::Same
    } else if ctx.mappings.similarities.any_scripted() || candidates::gives_nan(of) {
        Scores::Unordered
    } else {
        Scores::Ordered
    }
}

/// One shard's matches: its count, best score and best hits, and its aggregations when the request has any.
pub(crate) fn collect_target(
    meta: &IndexMeta,
    shard: &Shard,
    request: &SearchRequest,
    aggs: Option<&[aggs::Agg]>,
    plan: &Plan<'_>,
) -> Result<(Collected, Option<ShardAggs>), IndexError> {
    if let Some(hybrid) = &request.hybrid {
        return hybrid::gathered::collect(hybrid, (meta, shard), request, aggs, plan);
    }
    aggs::composite::check_size(aggs.unwrap_or_default())?;
    aggs::terms::check(aggs.unwrap_or_default(), &meta.settings.limits)?;
    let named = aggs.map(|aggs| aliased::aggs(aggs, meta));
    let aggs = named.as_deref();
    let searcher = shard.searcher();
    let ctx = Context {
        peers: plan.peers,
        ..Context::of((meta, shard), &searcher, plan.now)
    };
    limits::check_windows(request, &ctx)?;
    unmapped::check(&ctx, request, aggs)?;
    rescore::check(&request.rescore, &request.sort, &ctx)?;
    let groups = groups(request, meta)?;
    let narrow = &request.narrow;
    let hits_query = request.hits_query();
    inner_hits::named(&hits_query, ctx.limits.inner_result_window())?;
    // With no one else to see the matches it leaves out, `post_filter` is a filter of the query.
    let alone = aggs.is_none() && narrow.min_score.is_none() && narrow.terminate_after.is_none();
    let asked = if alone { &*hits_query } else { &request.query };
    let boosted = narrow.boosted(asked, &meta.name)?;
    let effective = filtered(&boosted, &request.filters, &meta.name);
    let effective = aliased::query(&effective, &meta.mappings, Some(ctx.names));
    let query = clauses::compile(&effective, &ctx)?;
    let gate = if alone {
        None
    } else {
        gate(request, plan, &ctx, is_counted(&effective, &query))?
    };
    let place = (shard.number(), meta.settings.number_of_shards);
    let query = slice::restrict(query, request.slice.as_ref(), &ctx, place)?;
    let bases = Arc::new(shard.bases(&searcher)?);
    // A total of collected documents has them all.
    let uncounted = if gate.as_ref().is_some_and(|gate| !gate.counted) {
        0
    } else {
        hit_count::uncounted(&effective, ctx.mappings, &searcher)
    };
    let fields = Arc::new(pick(&ctx, plan.fields, Documents::Matching(&effective))?);
    let collector = TopHits {
        fields: Arc::clone(&fields),
        keep: rescore::needed(&request.rescore, plan.keep),
        after: after(request, plan.fields)?,
        scoring: plan.scoring || fields.iter().any(SortField::needs_score),
        index: Arc::from(meta.name.as_str()),
        target: plan.target,
        place: plan.place,
        bases: Arc::clone(&bases),
        scores: scores(&*query, (&effective, &ctx)),
        sorted: schema::order_of(searcher.schema()).is_some() && is_kept_order(meta, &fields)?,
        // Past `track_total_hits` (plus the matches the count leaves out) the total shows only a lower bound.
        count: request
            .track_total_hits
            .unwrap_or(0)
            .saturating_add(uncounted),
        counted: Arc::default(),
        groups: groups.clone(),
    };
    let aggregation = aggs
        .map(|aggs| aggregation(aggs, plan, meta, &ctx, &bases))
        .transpose()?;
    let aggregating = aggregation.as_ref().map(|(_, aggregating)| aggregating);
    let mut collected = if let Some(gate) = gate {
        gate.search(&searcher, &query, &collector, aggregating)
    } else {
        let every = request.slice.is_none() && matches!(*effective, Query::MatchAll { .. });
        run(&searcher, (&query, every), collector, aggregating)
    }
    .map_err(|err| IndexError::from(std::io::Error::other(err)))?;
    collected.total = collected.total.saturating_sub(uncounted);
    // The hits of a search whose time is up are scored again in what is left to show them.
    let (rescored, _) = stop::within(None, || {
        rescore::run(&request.rescore, &mut collected, (&fields, plan.keep), &ctx)
    });
    rescored?;
    if let Some(globals) = aggregating.and_then(aggs::Aggregating::globals) {
        let query = every(request, &meta.name, &ctx)?;
        let query = slice::restrict(query, request.slice.as_ref(), &ctx, place)?;
        searcher
            .search(&*query, &globals)
            .map_err(|err| IndexError::from(std::io::Error::other(err)))?;
    }
    stop::check()?;
    let states = aggregation
        .map(|(plans, aggregating)| {
            let mut states = aggregating.states()?;
            let of = Finishing {
                meta,
                ctx: &ctx,
                bases: &bases,
                charge: plan.charge,
                visible: request.filters.get(&meta.name),
                is_alone: plan.is_alone,
            };
            finish(aggs.unwrap_or_default(), &plans, &mut states, &of)?;
            plan.charge.check("aggregations").map(|()| (plans, states))
        })
        .transpose()?;
    Ok((collected, states))
}

/// What `aggs` mean on the shard of `ctx`, an index of `meta`, and what collects them.
fn aggregation(
    aggs: &[aggs::Agg],
    plan: &Plan<'_>,
    meta: &IndexMeta,
    ctx: &Context<'_>,
    bases: &Arc<Vec<u64>>,
) -> Result<(Vec<aggs::plan::Plan>, aggs::Aggregating), IndexError> {
    let mut plans = aggs::plan::resolve(aggs, &meta.mappings, meta.masked_fields.as_ref())?;
    aggs::computed::attach(aggs, &mut plans, ctx)?;
    aggs::scripted::join(aggs, &mut plans, meta);
    aggs::filter::check_globals(aggs)?;
    aggs::composite::check_parents(aggs)?;
    aggs::usage::count(aggs, &plans);
    let mut aggregating = aggs::Aggregating::new(aggs, &plans, plan.charge)
        .timed(plan.clocks)
        .numbered(bases)
        .on(meta, ctx)?;
    if plan.is_alone {
        aggregating = aggregating.alone(ctx.searcher)?;
    }
    Ok((plans, aggregating))
}

/// Whether the index of `meta` keeps its documents as `fields` sorts them.
fn is_kept_order(meta: &IndexMeta, fields: &[SortField]) -> Result<bool, IndexError> {
    let order = &meta.mappings.order;
    if order.is_empty() || fields.is_empty() {
        return Ok(false);
    }
    // Of all fields: one that the user may not see does not order what they sort by.
    let kept = kept_order::fields(order, meta.mappings.all_fields())?;
    Ok(SortField::follow(&kept, fields))
}

/// What tells the groups of a `collapse` apart.
fn groups(request: &SearchRequest, meta: &IndexMeta) -> Result<Option<Arc<Groups>>, IndexError> {
    let collapse = request.collapse.as_ref();
    collapse
        .map(|collapse| Groups::of(meta, collapse).map(Arc::new))
        .transpose()
}

/// Every document of `index` that the search may see.
fn every(request: &SearchRequest, index: &str, ctx: &Context<'_>) -> Result<Compiled, IndexError> {
    let every = Query::MatchAll { boost: 1.0 };
    clauses::compile(&filtered(&every, &request.filters, index), ctx)
}

/// The sort values the hits come after.
fn after(
    request: &SearchRequest,
    fields: &[SortField],
) -> Result<Option<Arc<Vec<Key>>>, IndexError> {
    let Some(values) = &request.search_after else {
        return Ok(None);
    };
    let keys = fields
        .iter()
        .zip(values)
        .map(|(field, value)| field.after(value));
    Ok(Some(Arc::new(keys.collect::<Result<_, _>>()?)))
}

/// Every match of `query`, which matches `every` document or not, for the hits and the aggregations.
fn run(
    searcher: &Searcher,
    (query, every): (&Compiled, bool),
    hits: TopHits,
    aggs: Option<&aggs::Aggregating>,
) -> tantivy::Result<Collected> {
    let Some(aggs) = aggs.cloned() else {
        return searcher.search(&**query, &hits);
    };
    if hits.keep > 0 {
        let (collected, _) = searcher.search(&**query, &(hits, aggs))?;
        return Ok(collected);
    }
    // No hits to keep: the matches the aggregations collect anyway are the count.
    let total = searcher.search(&**query, &if every { aggs.every() } else { aggs })?;
    Ok(Collected {
        total,
        ..Collected::default()
    })
}

/// What `request` takes from its query's matches; `None` when it takes them all. `counted` is whether Lucene counts
/// them without collecting.
fn gate(
    request: &SearchRequest,
    plan: &Plan<'_>,
    ctx: &Context<'_>,
    counted: bool,
) -> Result<Option<Gate>, IndexError> {
    let narrow = &request.narrow;
    let filters = narrow.post_filter.is_some() || narrow.min_score.is_some();
    if !filters && narrow.terminate_after.is_none() {
        return Ok(None);
    }
    Ok(Some(Gate {
        post_filter: narrow
            .post_filter
            .as_ref()
            .map(|filter| clauses::compile(filter, ctx))
            .transpose()?,
        min_score: narrow.min_score,
        terminate_after: narrow.terminate_after,
        counted: counted && !filters && plan.keep == 0,
    }))
}
