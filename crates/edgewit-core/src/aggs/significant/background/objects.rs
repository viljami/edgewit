//! The background in an index with `nested` fields, where each object is a document of its own, as in OpenSearch. They
//! are counted by aggregations over the whole shard (ADR 0508).

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use tantivy::collector::Collector;

use super::{Significant, matching};
use crate::{
    aggs::{
        Aggregating,
        finish::{Shard, finish},
        include::Accept,
        plan::{self, Plan},
        request::{Agg, AggKind, Order, Source},
        state::{Bucket, State},
        terms::Options,
        values::Key,
    },
    error::IndexError,
    search::query::Query,
};

/// How many documents and objects the background has, and how many of them have each of the values `wanted`.
pub(super) fn counted(
    asked: &Significant,
    plan: &Plan,
    wanted: BTreeSet<Key>,
    shard: &Shard<'_>,
) -> Result<(u64, BTreeMap<Key, u64>), IndexError> {
    let mappings = &shard.ctx.mappings;
    let of_documents = if mappings.holds("", &plan.path) {
        wanted.clone()
    } else {
        BTreeSet::new()
    };
    let (mut all, mut counts) = super::counted(asked, plan, of_documents, shard)?;
    for key in &wanted {
        counts.entry(key.clone()).or_default();
    }
    let paths = mappings.all_fields().nested();
    let aggs: Vec<Agg> = paths
        .map(|path| {
            let is_held = !plan.path.is_empty() && mappings.holds(path, &plan.path);
            let values = if is_held {
                values(asked, plan, &wanted)
            } else {
                Vec::new()
            };
            let inside = match &asked.background {
                Some(filter) => vec![one(AggKind::Filter(Box::new(on_objects(filter))), values)],
                None => values,
            };
            one(AggKind::Nested(path.to_owned()), inside)
        })
        .collect();
    for bucket in run(&aggs, wanted, shard)? {
        let bucket = match asked.background {
            Some(_) => bucket.subs.into_iter().find_map(only),
            None => Some(bucket),
        };
        let Some(bucket) = bucket else {
            continue;
        };
        all += bucket.count;
        for (state, key) in bucket.subs.into_iter().zip(0..) {
            match state {
                State::Buckets(buckets) => {
                    for (key, bucket) in buckets.into_sorted() {
                        *counts.entry(key).or_default() += bucket.count;
                    }
                }
                // Those of a word, in the order of the words.
                state => {
                    if let (Some(bucket), Some(count)) = (only(state), counts.values_mut().nth(key))
                    {
                        *count += bucket.count;
                    }
                }
            }
        }
    }
    Ok((all, counts))
}

/// What counts the objects with each of the values `wanted` of the field of `plan`.
fn values(asked: &Significant, plan: &Plan, wanted: &BTreeSet<Key>) -> Vec<Agg> {
    if asked.texts.is_some() {
        let word = |key: &Key| {
            let value = match key {
                Key::Text(word) => word.to_string().into(),
                _ => serde_json::Value::Null,
            };
            let term = Query::Term {
                field: plan.path.clone(),
                value,
                boost: 1.0,
            };
            one(AggKind::Filter(Box::new(term)), Vec::new())
        };
        return wanted.iter().map(word).collect();
    }
    let terms = AggKind::Terms {
        size: usize::MAX,
        min_doc_count: 1,
        order: vec![Order::Count { ascending: false }],
        options: Box::new(Options::default()),
    };
    let mut terms = one(terms, Vec::new());
    terms.source.field = Some(plan.path.clone());
    vec![terms]
}

fn one(kind: AggKind, subs: Vec<Agg>) -> Agg {
    Agg {
        name: String::new(),
        kind,
        source: Source::default(),
        subs,
        meta: None,
    }
}

/// The bucket of an aggregation that has one.
fn only(state: State) -> Option<Bucket> {
    match state {
        State::Ranges(buckets) => buckets.into_iter().next(),
        _ => None,
    }
}

/// The bucket of each of `aggs` over the documents of `shard` that may show, with no values but `wanted`.
fn run(aggs: &[Agg], wanted: BTreeSet<Key>, shard: &Shard<'_>) -> Result<Vec<Bucket>, IndexError> {
    let io = |err| IndexError::from(std::io::Error::other(err));
    let mut plans = plan::resolve(
        aggs,
        &shard.meta.mappings,
        shard.meta.masked_fields.as_ref(),
    )?;
    let accept = Arc::new(Accept::Set {
        include: Some(wanted),
        exclude: None,
    });
    accepting(aggs, &mut plans, &accept);
    let counting = Aggregating::new(aggs, &plans, shard.charge).on(shard.meta, shard.ctx)?;
    let every = Query::MatchAll { boost: 1.0 };
    let weight = matching(shard.visible.unwrap_or(&every), shard.ctx)?;
    for (segment, reader) in (0..).zip(shard.ctx.searcher.segment_readers()) {
        counting
            .collect_segment(&*weight, segment, reader)
            .map_err(io)?;
    }
    let mut states = counting.states()?;
    finish(aggs, &plans, &mut states, shard)?;
    Ok(states.into_iter().filter_map(only).collect())
}

/// Lets the `terms` among `aggs` take only the values of `accept`.
fn accepting(aggs: &[Agg], plans: &mut [Plan], accept: &Arc<Accept>) {
    for (agg, plan) in aggs.iter().zip(plans) {
        if matches!(agg.kind, AggKind::Terms { .. }) {
            plan.accept = Some(Arc::clone(accept));
        }
        accepting(&agg.subs, &mut plan.subs, accept);
    }
}

/// `filter` on objects: what it asks of their documents by `nested` finds none of them.
fn on_objects(filter: &Query) -> Query {
    let mut filter = filter.clone();
    without_nested(&mut filter);
    filter
}

fn without_nested(query: &mut Query) {
    match query {
        Query::Nested(_) => *query = Query::MatchNone,
        Query::Bool(bool) => {
            let clauses = [
                &mut bool.must,
                &mut bool.filter,
                &mut bool.should,
                &mut bool.must_not,
            ];
            clauses.into_iter().flatten().for_each(without_nested);
        }
        Query::DisMax { queries, .. } => queries.iter_mut().for_each(without_nested),
        Query::ConstantScore { filter, .. } => without_nested(filter),
        _ => {}
    }
}
