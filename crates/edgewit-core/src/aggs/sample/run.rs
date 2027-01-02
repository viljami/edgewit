//! Runs the aggregations inside a sampler on the best documents, once the shard knows them.

use std::collections::BTreeMap;

use tantivy::{
    DocId, Score,
    collector::{Collector, SegmentCollector},
};

use super::Pick;
use crate::{
    aggs::{
        Agg, Aggregating,
        finish::{Shard, finish},
        objects::Chosen,
        plan::{self, Plan},
        request::{AggKind, Source},
        state::{Bucket, State},
    },
    error::IndexError,
};

/// The bucket of a sampler with `picks`: documents, or the objects at `scope`.
pub(super) fn run(
    (agg, plan): (&Agg, &Plan),
    mut picks: Vec<Pick>,
    shard: &Shard<'_>,
    scope: &str,
) -> Result<Bucket, IndexError> {
    picks.sort_unstable_by_key(|pick| (pick.segment, pick.doc, pick.object));
    let count = u64::try_from(picks.len()).unwrap_or(u64::MAX);
    if scope.is_empty() {
        let subs = on((&agg.subs, &plan.subs), &picks, shard)?;
        return Ok(Bucket { count, subs });
    }
    // The way from the documents to the objects once more, without what they are not in a bucket of.
    let mut way = Agg {
        name: String::new(),
        kind: AggKind::Nested(scope.to_owned()),
        source: Source::default(),
        subs: Vec::new(),
        meta: None,
    };
    let mut plans = plan::resolve(std::slice::from_ref(&way), &shard.meta.mappings, None)?;
    way.subs.clone_from(&agg.subs);
    for led in &mut plans {
        led.subs.clone_from(&plan.subs);
    }
    let found = on((std::slice::from_ref(&way), &plans), &picks, shard)?;
    let subs = found.into_iter().find_map(|state| match state {
        State::Ranges(buckets) => buckets.into_iter().next(),
        _ => None,
    });
    let subs = subs.map_or_else(|| State::all(&agg.subs, true), |bucket| bucket.subs);
    Ok(Bucket { count, subs })
}

/// What `aggs`, resolved as `plans`, find in the documents of `picks`, or in their objects.
fn on(
    (aggs, plans): (&[Agg], &[Plan]),
    picks: &[Pick],
    shard: &Shard<'_>,
) -> Result<Vec<State>, IndexError> {
    let io = |err| IndexError::from(std::io::Error::other(err));
    let inside = Aggregating::new(aggs, plans, shard.charge)
        .numbered(shard.bases)
        .on(shard.meta, shard.ctx)?;
    for run in picks.chunk_by(|a, b| a.segment == b.segment) {
        let segment = run[0].segment;
        let reader = shard.ctx.searcher.segment_reader(segment);
        let mut child = inside.for_segment(segment, reader).map_err(io)?;
        let mut docs: BTreeMap<DocId, Score> = BTreeMap::new();
        let mut chosen = Chosen::default();
        for pick in run {
            docs.insert(pick.doc, pick.score);
            if let Some(object) = pick.object {
                chosen.add(pick.doc, object);
            }
        }
        if run[0].object.is_some() {
            child.choose(chosen);
        }
        for (doc, score) in docs {
            child.collect(doc, score);
        }
        child.harvest();
    }
    let mut states = inside.states()?;
    finish(aggs, plans, &mut states, shard)?;
    Ok(states)
}
