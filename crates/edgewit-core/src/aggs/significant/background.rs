//! What a shard does once a search has run: it looks up how many documents of the background have each value, and keeps the
//! values with the best scores.

use std::collections::{BTreeMap, BTreeSet};

use tantivy::{DocId, DocSet, SegmentReader, TERMINATED, Term, query::Weight};

use super::{Significant, heuristic::Counts, text};
use crate::{
    aggs::{
        empty_terms::{matching, rows, values},
        finish::Shard,
        keyed::Keyed,
        nested::waits,
        plan::Plan,
        request::{Agg, AggKind},
        state::{Bucket, State},
        values::{Key, Typed, Val},
    },
    breaker,
    error::IndexError,
    fields::{self, INDEX},
    search::{
        compile::{Context, keyword_term, number_term},
        query::{Bool, Query},
    },
    stop::{self, Pace},
};

/// About what the count of one value takes.
const COUNT: usize = 96;

mod objects;

/// Finishes the `states` of `aggs`, those of `shard`, where only the documents that may show count.
///
/// # Errors
///
/// Those of the background's query and of the heuristic, and any tantivy failure.
pub fn settle(
    aggs: &[Agg],
    plans: &[Plan],
    states: &mut [State],
    shard: &Shard<'_>,
) -> Result<(), IndexError> {
    if is_in(aggs) {
        level(aggs, plans, vec![states], shard)?;
    }
    Ok(())
}

fn is_in(aggs: &[Agg]) -> bool {
    let is = |agg: &Agg| matches!(agg.kind, AggKind::Significant(_)) || is_in(&agg.subs);
    aggs.iter().any(is)
}

/// Finishes one level of aggregations, `places` being the states each bucket above holds for it.
fn level(
    aggs: &[Agg],
    plans: &[Plan],
    places: Vec<&mut [State]>,
    shard: &Shard<'_>,
) -> Result<(), IndexError> {
    for ((agg, plan), mut row) in aggs.iter().zip(plans).zip(rows(aggs, places)) {
        if let AggKind::Significant(asked) = &agg.kind {
            choose((agg, asked), plan, &mut row, shard)?;
        }
        if is_in(&agg.subs) && !waits(&agg.kind) {
            for state in &mut row {
                // Buckets joined later would count the background of each.
                if let (AggKind::Varied(asked), State::Varied(found)) = (&agg.kind, &mut **state) {
                    found.join(agg, asked);
                }
            }
            let buckets = row.iter_mut().flat_map(|state| state.buckets_mut());
            let below = buckets.map(|bucket| &mut *bucket.subs).collect();
            level(&agg.subs, &plan.subs, below, shard)?;
        }
    }
    Ok(())
}

/// Scores the values of each of `states` and keeps the best.
fn choose(
    (agg, asked): (&Agg, &Significant),
    plan: &Plan,
    states: &mut [&mut State],
    shard: &Shard<'_>,
) -> Result<(), IndexError> {
    let ctx = shard.ctx;
    let mut founds: Vec<_> = states
        .iter_mut()
        .filter_map(|state| match &mut **state {
            State::Significant(found) => Some(&mut **found),
            _ => None,
        })
        .collect();
    if plan.typed == Typed::Unmapped {
        // The documents of a shard without the field do not count.
        for found in founds {
            found.documents = 0;
        }
        return Ok(());
    }
    if founds.iter().any(|found| found.is_unread) {
        return Err(std::io::Error::other("the text of a document could not be read").into());
    }
    let fills = asked.min_doc_count == 0 && asked.shard_min_doc_count == 0;
    let fills = fills && asked.texts.is_none();
    let mut wanted = BTreeSet::new();
    for found in &mut founds {
        let kept = found.buckets.iter();
        let kept = kept.filter(|(_, bucket)| bucket.count >= asked.shard_min_doc_count);
        wanted.extend(kept.map(|(key, _)| key.clone()));
    }
    if fills {
        // The values that no document of a bucket has are sent on too, so that the background counts of all shards add up.
        let visible = shard
            .visible
            .map(|query| matching(query, ctx))
            .transpose()?;
        wanted.extend(values((agg, plan), (ctx, visible.as_deref()))?);
    }
    breaker::grew(wanted.len() * COUNT);
    let by = asked.heuristic.scorer(&plan.scripts)?;
    let (background, counts) = if ctx.mappings.all_fields().has_nested() {
        objects::counted(asked, plan, wanted, shard)?
    } else {
        counted(asked, plan, wanted, shard)?
    };
    for found in founds {
        found.background = Some(background);
        if stop::shown() {
            // Counts of a part of the background make no score.
            found.buckets = Keyed::default();
            continue;
        }
        let mut scored = Vec::new();
        if fills {
            for key in counts.keys() {
                found
                    .buckets
                    .bucket(key.clone(), || Bucket::new(&agg.subs, true));
            }
        }
        for (key, bucket) in std::mem::take(&mut found.buckets).into_sorted() {
            let Some(&with) = counts.get(&key) else {
                continue;
            };
            let score = by.score(&Counts {
                with: bucket.count,
                documents: found.documents,
                background_with: with,
                background,
            })?;
            scored.push((score, key, bucket, with));
        }
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        scored.truncate(asked.shard_size());
        for (_, key, bucket, with) in scored {
            found.counts.insert(key.clone(), with);
            found.buckets.bucket(key, || bucket);
        }
    }
    Ok(())
}

/// How many documents the background has, and how many of them have each of the values `wanted`.
fn counted(
    asked: &Significant,
    plan: &Plan,
    wanted: BTreeSet<Key>,
    &Shard { ctx, visible, .. }: &Shard<'_>,
) -> Result<(u64, BTreeMap<Key, u64>), IndexError> {
    let filters: Vec<Query> = [asked.background.as_ref(), visible]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    let io = |err| IndexError::from(std::io::Error::other(err));
    if asked.texts.is_some() {
        let query = (!filters.is_empty()).then(|| all_of(filters));
        let weight = query.map(|query| matching(&query, ctx)).transpose()?;
        let mut counts = wanted.into_iter().map(|key| (key, 0)).collect();
        let all = text::tally(plan, ctx, weight.as_deref(), &mut counts).map_err(io)?;
        return Ok((all, counts));
    }
    if filters.is_empty() {
        let segments = ctx.searcher.segment_readers().iter();
        let all = segments.map(|segment| u64::from(segment.max_doc())).sum();
        let term = |key: &Key| indexed_term(ctx, &plan.path, &plan.typed, key);
        if wanted.iter().all(|key| term(key).is_some()) {
            let count = |key: Key| {
                let with = term(&key).map_or(Ok(0), |term| ctx.searcher.doc_freq(&term));
                Ok((key, with.map_err(io)?))
            };
            let counts = wanted.into_iter().map(count);
            return Ok((all, counts.collect::<Result<_, IndexError>>()?));
        }
        let mut counts = wanted.into_iter().map(|key| (key, 0)).collect();
        tally(plan, ctx, None, &mut counts).map_err(io)?;
        return Ok((all, counts));
    }
    let weight = matching(&all_of(filters), ctx)?;
    let mut counts = wanted.into_iter().map(|key| (key, 0)).collect();
    let all = tally(plan, ctx, Some(&*weight), &mut counts).map_err(io)?;
    Ok((all, counts))
}

/// The term of the documents with the value `key` at `path`; `None` for a type whose values only the columns hold.
pub(super) fn indexed_term(
    ctx: &Context<'_>,
    path: &str,
    typed: &Typed,
    key: &Key,
) -> Option<Term> {
    if fields::is_reserved(path) {
        return None;
    }
    match (typed, key) {
        (Typed::Keyword | Typed::Ip, Key::Text(text)) => Some(keyword_term(ctx, path, text)),
        (Typed::Integer, Key::Long(number)) => Some(number_term(ctx, path, *number)),
        _ => None,
    }
}

fn all_of(filter: Vec<Query>) -> Query {
    Query::Bool(Bool {
        filter,
        ..Bool::default()
    })
}

/// Counts the documents that `weight` matches, or all, and adds to `counts` how many of them have each value.
fn tally(
    plan: &Plan,
    ctx: &Context<'_>,
    weight: Option<&dyn Weight>,
    counts: &mut BTreeMap<Key, u64>,
) -> tantivy::Result<u64> {
    let mut all = 0;
    let mut found: Vec<Val> = Vec::new();
    for segment in ctx.searcher.segment_readers() {
        let columns = plan.stored(segment)?;
        each(segment, weight, |doc| {
            all += 1;
            if plan.path == INDEX {
                // Every document has it, and no column.
                for count in counts.values_mut() {
                    *count += 1;
                }
                return;
            }
            plan.typed.values_into(&columns, doc, &mut found);
            let mut before = None;
            for key in found.iter().map(Val::key) {
                if before.as_ref() != Some(&key)
                    && let Some(count) = counts.get_mut(&key)
                {
                    *count += 1;
                }
                before = Some(key);
            }
        })?;
    }
    Ok(all)
}

/// Gives `take` the live documents of `segment` that `weight` matches, or all of them, until the search must stop.
pub(in crate::aggs) fn each(
    segment: &SegmentReader,
    weight: Option<&dyn Weight>,
    mut take: impl FnMut(DocId),
) -> tantivy::Result<()> {
    let mut pace = Pace::default();
    let alive = segment.alive_bitset();
    let mut take = |doc| {
        if alive.is_none_or(|alive| alive.is_alive(doc)) {
            take(doc);
        }
    };
    let Some(weight) = weight else {
        let docs = (0..segment.max_doc()).take_while(|_| !pace.shown());
        docs.for_each(take);
        return Ok(());
    };
    let mut docs = weight.scorer(segment, 1.0)?;
    while docs.doc() != TERMINATED && !pace.shown() {
        take(docs.doc());
        docs.advance();
    }
    Ok(())
}
