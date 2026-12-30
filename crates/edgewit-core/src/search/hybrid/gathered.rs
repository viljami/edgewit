//! What one shard answers to a `hybrid`: the best hits of each query, and the count and aggregations of what any of them
//! finds.

use std::{collections::HashSet, sync::Arc};

use tantivy::Searcher;

use super::{Hybrid, NO_SCROLL, scored, sorted};
use crate::{
    aggs::Agg,
    catalog::IndexMeta,
    error::IndexError,
    search::{
        annotate::Explain,
        collapse::groups::{Groups, SegmentGroups},
        collect::{Collected, Hit, best},
        compile::Context,
        narrow::Narrow,
        one_shard::{Plan, ShardAggs, collect_target},
        request::{Paging, SearchRequest},
        rescore, uncreated,
    },
    shard::Shard,
};

/// The least score: as in OpenSearch, a query does not find a document that it scores 0.
const ABOVE_NOTHING: f32 = f32::from_bits(1);

/// The best hits of each query on a shard, first to last: their ids across the shard, and their scores.
pub type Legs = Vec<Vec<(u64, f32)>>;

/// The part of `hybrid`, the query of `request`, on one shard. Its hits are those that any query keeps, in no order.
pub(in crate::search) fn collect(
    hybrid: &Hybrid,
    (meta, shard): (&IndexMeta, &Shard),
    request: &SearchRequest,
    aggs: Option<&[Agg]>,
    plan: &Plan<'_>,
) -> Result<(Collected, Option<ShardAggs>), IndexError> {
    let searcher = shard.searcher();
    let ctx = Context::of((meta, shard), &searcher, plan.now);
    rescore::check(&request.rescore, &request.sort, &ctx)?;
    let keep = check(hybrid, request, &ctx)?;
    let single = SearchRequest {
        hybrid: None,
        aggs: None,
        narrow: Narrow {
            // That of the request is a bound of the joined scores.
            min_score: (!hybrid.queries.iter().all(scored::always)).then_some(ABOVE_NOTHING),
            ..request.narrow.clone()
        },
        // The best hit of a group is that of the joined scores.
        collapse: None,
        ..request.clone()
    };
    let counts = request.track_total_hits.is_some() || aggs.is_some();
    let (mut all, states) = if counts {
        let union = SearchRequest {
            rescore: Vec::new(),
            search_after: None,
            ..single.clone()
        };
        collect_target(meta, shard, &union, aggs, &Plan { keep: 0, ..*plan })?
    } else {
        (Collected::default(), None)
    };
    all.max_score = None;
    all.stopped &= request.narrow.terminate_after.is_some();
    let mut one = SearchRequest {
        track_total_hits: None,
        ..single
    };
    let most = i64::try_from(keep).unwrap_or(i64::MAX);
    for rescore in &mut one.rescore {
        rescore.window = rescore.window.min(most);
    }
    let (mut legs, mut seen) = (Legs::new(), HashSet::new());
    for query in &hybrid.queries {
        one.query = query.clone();
        // The best hit alone still gives the search its `max_score`.
        let few = Plan {
            keep: keep.max(1),
            // An explanation has them, whatever the hits are sorted by.
            scoring: plan.scoring || request.explain != Explain::No,
            ..*plan
        };
        let (mut found, _) = collect_target(meta, shard, &one, None, &few)?;
        best(plan.fields, &mut found.hits, few.keep);
        all.stopped |= found.stopped && request.narrow.terminate_after.is_some();
        for hit in &found.hits {
            all.max_score = Some(all.max_score.map_or(hit.score, |most| most.max(hit.score)));
        }
        found.hits.truncate(keep);
        legs.push(
            found
                .hits
                .iter()
                .map(|hit| (hit.global, hit.score))
                .collect(),
        );
        let new = found.hits.into_iter().filter(|hit| seen.insert(hit.global));
        all.hits.extend(new);
    }
    all.legs = Some(legs);
    if let Some(collapse) = &request.collapse {
        let groups = Arc::new(Groups::of(meta, collapse)?);
        name_groups(&groups, &searcher, &mut all.hits)?;
    }
    Ok((all, states))
}

/// Says which of `groups` each of `hits` is in.
fn name_groups(
    groups: &Arc<Groups>,
    searcher: &Searcher,
    hits: &mut [Hit],
) -> Result<(), IndexError> {
    hits.sort_unstable_by_key(|hit| hit.address);
    for hits in hits.chunk_by_mut(|a, b| a.address.segment_ord == b.address.segment_ord) {
        let reader = searcher.segment_reader(hits[0].address.segment_ord);
        let mut groups = SegmentGroups::open(groups, reader)
            .map_err(|err| IndexError::from(std::io::Error::other(err)))?;
        for hit in hits {
            let group = groups.of(hit.address.doc_id);
            hit.group = Some(groups.named(group));
        }
    }
    Ok(())
}

/// How many hits each query of `hybrid` keeps, once what `request` asks fits a `hybrid`.
fn check(hybrid: &Hybrid, request: &SearchRequest, ctx: &Context<'_>) -> Result<usize, IndexError> {
    let depth = hybrid.depth.map(|depth| match u64::try_from(depth) {
        Ok(0) => Err("pagination_depth must not be zero"),
        Err(_) => Err("pagination_depth should be greater than 0"),
        Ok(depth) if depth > ctx.limits.result_window() => {
            Err("pagination_depth should be less than or equal to index.max_result_window setting")
        }
        Ok(depth) => Ok(depth),
    });
    let depth = depth
        .transpose()
        .map_err(|why| uncreated::refused(ctx, why))?;
    if request.paging == Paging::Scroll {
        return Err(IndexError::illegal_argument(NO_SCROLL));
    }
    if depth.is_none() && request.from > 0 {
        let why = "pagination_depth param is missing in the search request";
        return Err(IndexError::illegal_argument(why));
    }
    sorted::check(request)?;
    Ok(usize::try_from(depth.unwrap_or(request.size)).unwrap_or(usize::MAX))
}
