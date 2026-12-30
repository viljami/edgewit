//! The buckets without documents that `terms` shows with `min_doc_count: 0`: every value of the field on the shard,
//! added once all matches are collected. Where a filter hides documents, a role's or an alias's, only the values of those
//! it shows.

use std::collections::BTreeSet;

use tantivy::{
    DocSet, TERMINATED,
    query::{EnableScoring, Weight},
};

use super::{
    nested::is_apart,
    plan::Plan,
    reader::Reader,
    request::{Agg, AggKind, Order},
    state::{Bucket, State},
    values::{Key, Typed, Val},
};
use crate::{
    error::IndexError,
    search::{clauses, column::Columns, compile::Context, query::Query},
    stop::{self, Pace},
};

/// Adds the empty buckets to `states`, those of the shard `ctx` is on, where only what `filter` matches may show.
///
/// # Errors
///
/// Any tantivy failure reading a column, and those of `filter`.
pub fn fill(
    aggs: &[Agg],
    plans: &[Plan],
    states: &mut [State],
    ctx: &Context<'_>,
    filter: Option<&Query>,
) -> Result<(), IndexError> {
    if !has(aggs) {
        return Ok(());
    }
    let shown = filter.map(|filter| matching(filter, ctx)).transpose()?;
    level(aggs, plans, vec![states], (ctx, shown.as_deref()))
}

/// What finds the documents of the shard `ctx` is on that `query` matches.
///
/// # Errors
///
/// Those of the query.
pub(super) fn matching(query: &Query, ctx: &Context<'_>) -> Result<Box<dyn Weight>, IndexError> {
    Ok(clauses::compile(query, &ctx.unscored())?
        .weight(EnableScoring::disabled_from_searcher(ctx.searcher))
        .map_err(std::io::Error::other)?)
}

/// A shard, and what matches the documents of it that may show; `None` for all.
pub(super) type Shown<'a> = (&'a Context<'a>, Option<&'a dyn Weight>);

/// Whether any of `aggs`, at any depth, shows empty terms. Those on objects do not.
fn has(aggs: &[Agg]) -> bool {
    aggs.iter()
        .any(|agg| shows_empty(agg) || !is_apart(&agg.kind) && has(&agg.subs))
}

fn shows_empty(agg: &Agg) -> bool {
    matches!(
        agg.kind,
        AggKind::Terms {
            min_doc_count: 0,
            ..
        }
    )
}

/// The states of each of `aggs`, `places` being those that each bucket above holds for all of them.
pub(super) fn rows<'a>(aggs: &[Agg], places: Vec<&'a mut [State]>) -> Vec<Vec<&'a mut State>> {
    let mut rows: Vec<Vec<&mut State>> = aggs.iter().map(|_| Vec::new()).collect();
    for states in places {
        for (row, state) in rows.iter_mut().zip(states) {
            row.push(state);
        }
    }
    rows
}

/// Fills one level of aggregations, `places` being the states each bucket above holds for it.
fn level(
    aggs: &[Agg],
    plans: &[Plan],
    places: Vec<&mut [State]>,
    shown: Shown<'_>,
) -> Result<(), IndexError> {
    for ((agg, plan), mut row) in aggs.iter().zip(plans).zip(rows(aggs, places)) {
        if is_apart(&agg.kind) {
            continue;
        }
        if has(&agg.subs) {
            let mut below: Vec<&mut [State]> = Vec::new();
            for state in &mut row {
                below.extend(state.buckets_mut().map(|bucket| &mut *bucket.subs));
            }
            level(&agg.subs, &plan.subs, below, shown)?;
        }
        if shows_empty(agg) {
            let mut keys = None;
            for state in row {
                let State::Buckets(buckets) = state else {
                    continue;
                };
                if is_full(agg, buckets.len()) {
                    continue;
                }
                let keys = match &keys {
                    Some(keys) => keys,
                    None => keys.insert(values((agg, plan), shown)?),
                };
                for key in keys {
                    buckets.bucket(key.clone(), || Bucket::new(&agg.subs, true));
                }
            }
        }
    }
    Ok(())
}

/// Whether the `count` buckets that have documents are all the aggregation shows.
fn is_full(agg: &Agg, count: usize) -> bool {
    match &agg.kind {
        AggKind::Terms { size, order, .. } => {
            matches!(order.first(), Some(Order::Count { ascending: false })) && count >= *size
        }
        _ => false,
    }
}

/// Every value of the field of `plan` on the shard that may get a bucket.
pub(super) fn values(
    (agg, plan): (&Agg, &Plan),
    (ctx, shown): Shown<'_>,
) -> Result<BTreeSet<Key>, IndexError> {
    let mut keys = BTreeSet::new();
    if plan.computed.is_some() {
        return computed((agg, plan), (ctx, shown));
    }
    if plan.path.is_empty() {
        return Ok(keys);
    }
    let mut found = Vec::new();
    let mut add = |columns: &Columns, doc| {
        plan.typed.values_into(columns, doc, &mut found);
        keys.extend(found.iter().map(Val::key));
    };
    let mut texts = BTreeSet::new();
    let mut pace = Pace::default();
    for reader in ctx.searcher.segment_readers() {
        let columns = plan.columns(reader).map_err(std::io::Error::other)?;
        if let Some(shown) = shown {
            let mut docs = shown.scorer(reader, 1.0).map_err(std::io::Error::other)?;
            while docs.doc() != TERMINATED && !pace.shown() {
                add(&columns, docs.doc());
                docs.advance();
            }
            continue;
        }
        match columns.only_text() {
            Some(column) if matches!(plan.typed, Typed::Keyword | Typed::Ip) => {
                let mut text = String::new();
                for ord in 0..column.num_terms() {
                    if pace.shown() {
                        break;
                    }
                    text.clear();
                    column.ord_to_str(u64::try_from(ord).unwrap_or(u64::MAX), &mut text)?;
                    texts.insert(Key::Text(text.as_str().into()));
                }
            }
            _ => {
                let docs = (0..reader.max_doc()).take_while(|_| !pace.shown());
                docs.for_each(|doc| add(&columns, doc));
            }
        }
    }
    keys.append(&mut texts);
    keys.extend(plan.missing.as_ref().map(Val::key));
    if let Some(accept) = &plan.accept {
        keys.retain(|key| accept.takes(key));
    }
    Ok(keys)
}

/// The same where a script gives the values, which runs on each document that may show.
fn computed(
    (agg, plan): (&Agg, &Plan),
    (ctx, shown): Shown<'_>,
) -> Result<BTreeSet<Key>, IndexError> {
    let bare = Agg {
        subs: Vec::new(),
        ..agg.clone()
    };
    let mut keys = BTreeSet::new();
    let mut pace = Pace::default();
    for (segment, reader) in (0..).zip(ctx.searcher.segment_readers()) {
        let plans = std::slice::from_ref(plan);
        let opened = Reader::open(std::slice::from_ref(&bare), plans, reader, segment, true);
        let mut opened = opened.map_err(std::io::Error::other)?;
        let Some(opened) = opened.first_mut() else {
            continue;
        };
        let mut add = |doc| {
            opened.read_values(plan, doc);
            keys.extend(opened.values.iter().map(Val::key));
        };
        if let Some(shown) = shown {
            let mut docs = shown.scorer(reader, 1.0).map_err(std::io::Error::other)?;
            while docs.doc() != TERMINATED && !pace.shown() {
                add(docs.doc());
                docs.advance();
            }
        } else {
            let alive = reader.alive_bitset();
            let docs = 0..reader.max_doc();
            let docs = docs.filter(|doc| alive.is_none_or(|alive| alive.is_alive(*doc)));
            docs.take_while(|_| !pace.shown()).for_each(add);
        }
    }
    stop::check()?;
    Ok(keys)
}
