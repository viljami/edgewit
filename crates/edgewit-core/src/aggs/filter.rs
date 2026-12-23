//! The buckets a query or a missing value makes: `filter`, `filters`, `adjacency_matrix`, `missing` and `global`. The queries run beside
//! the search's own: for each block of matches, [`mark`] finds the documents of the block that each query matches, and
//! [`collect`] adds those of a bucket above to the buckets here.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/filter/>
//! <https://docs.opensearch.org/3.10/aggregations/bucket/missing/>
//! <https://docs.opensearch.org/3.10/aggregations/bucket/global/>

use tantivy::{
    DocId, SegmentReader, TERMINATED,
    query::{EnableScoring, Scorer, Weight},
};

use super::{
    adjacency::{self, Matrix},
    block,
    keyed::Keyed,
    nested::is_nested,
    plan::Plan,
    reader::Reader,
    request::{Agg, AggKind},
    state::{Bucket, State},
    values::Key,
};
use crate::{
    error::IndexError,
    json_tree::Node,
    search::{
        clauses,
        column::Test,
        compile::Context,
        query::{self, Query},
    },
};

/// The aggregation of type `kind` called `name` with the body `node`, or `None` when it is none of `filter`, `global` and
/// `adjacency_matrix`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for a body that is no object or a parameter of `global`, and those of the query.
pub fn parse(kind: &str, name: &str, node: &Node) -> Result<Option<AggKind>, IndexError> {
    if !matches!(kind, "filter" | "global" | "adjacency_matrix") {
        return Ok(None);
    }
    let Some(fields) = node.fields() else {
        return Err(IndexError::parsing(
            format!(
                "Expected [START_OBJECT] under [{kind}], but got a [{}] in [{name}]",
                node.token()
            ),
            node.pos,
        ));
    };
    if kind == "adjacency_matrix" {
        return adjacency::parse(name, node).map(Some);
    }
    if kind == "filter" {
        return Ok(Some(AggKind::Filter(Box::new(query::parse(node)?))));
    }
    match fields.first() {
        Some(field) => Err(IndexError::parsing(
            format!(
                "Expected [FIELD_NAME] under a [START_OBJECT], but got a [{}] in [{name}]",
                field.value.token()
            ),
            field.value.pos,
        )),
        None => Ok(Some(AggKind::Global)),
    }
}

/// Refuses a `global` inside another aggregation.
///
/// # Errors
///
/// OpenSearch's `aggregation_execution_exception`.
pub fn check_globals(aggs: &[Agg]) -> Result<(), IndexError> {
    for agg in aggs {
        if let Some(inner) = agg
            .subs
            .iter()
            .find(|sub| matches!(sub.kind, AggKind::Global))
        {
            return Err(IndexError::of(
                crate::error::ErrorKind::AggregationExecutionException,
                format!(
                    "Aggregation [{}] cannot have a global sub-aggregation [{}]. Global aggregations can only be \
                     defined as top level aggregations",
                    agg.name, inner.name
                ),
            ));
        }
        check_globals(&agg.subs)?;
    }
    Ok(())
}

/// The queries of `agg`'s own buckets.
#[must_use]
pub fn queries(agg: &Agg) -> Vec<&Query> {
    match &agg.kind {
        AggKind::Filter(query) => vec![query],
        AggKind::Filters(filters) => filters.filters.iter().map(|(_, query)| query).collect(),
        AggKind::Adjacency(matrix) => matrix.filters.iter().map(|(_, query)| query).collect(),
        _ => Vec::new(),
    }
}

/// The queries of `aggs` and of the aggregations inside that see the same documents, ready to run where `ctx` is.
///
/// # Errors
///
/// Those of the queries.
pub fn compile(aggs: &[Agg], ctx: &Context<'_>) -> Result<Vec<Box<dyn Weight>>, IndexError> {
    let mut weights = Vec::new();
    for agg in aggs {
        for query in queries(agg) {
            let weight = clauses::compile(query, &ctx.unscored())?
                .weight(EnableScoring::disabled_from_searcher(ctx.searcher))
                .map_err(std::io::Error::other)?;
            weights.push(weight);
        }
        if !is_nested(&agg.kind) {
            weights.extend(compile(&agg.subs, ctx)?);
        }
    }
    Ok(weights)
}

/// One query over a segment.
pub struct Matching {
    scorer: Box<dyn Scorer>,
    /// The documents of the block it matches, in order.
    found: Vec<DocId>,
}

/// Gives `readers`, those of `aggs` in `segment`, their queries from `weights`, which [`compile`] made for `aggs`.
///
/// # Errors
///
/// Any tantivy failure.
pub fn open<'a>(
    aggs: &[Agg],
    readers: &mut [Reader],
    weights: &mut impl Iterator<Item = &'a Box<dyn Weight>>,
    segment: &SegmentReader,
) -> tantivy::Result<()> {
    for (agg, reader) in aggs.iter().zip(readers) {
        reader.matching = weights
            .by_ref()
            .take(queries(agg).len())
            .map(|weight| {
                Ok(Matching {
                    scorer: weight.scorer(segment, 1.0)?,
                    found: Vec::new(),
                })
            })
            .collect::<tantivy::Result<_>>()?;
        if !is_nested(&agg.kind) {
            open(&agg.subs, &mut reader.subs, weights, segment)?;
        }
    }
    Ok(())
}

/// Finds which of `docs`, the next block in order, the queries of `readers` match.
pub fn mark(aggs: &[Agg], readers: &mut [Reader], docs: &[DocId]) {
    for (agg, reader) in aggs.iter().zip(readers) {
        for matching in &mut reader.matching {
            matching.advance(docs);
        }
        if !is_nested(&agg.kind) {
            mark(&agg.subs, &mut reader.subs, docs);
        }
    }
}

impl Matching {
    fn advance(&mut self, docs: &[DocId]) {
        self.found.clear();
        for &doc in docs {
            let mut at = self.scorer.doc();
            if at < doc {
                at = self.scorer.seek(doc);
            }
            if at == TERMINATED {
                break;
            }
            if at == doc {
                self.found.push(doc);
            }
        }
    }

    fn has(&self, doc: DocId) -> bool {
        self.found.binary_search(&doc).is_ok()
    }

    /// Which of `docs`, in order, the query matches: a bit for each.
    fn bits(&self, docs: &[DocId]) -> Vec<u64> {
        let mut bits = vec![0; docs.len().div_ceil(64)];
        let mut place = 0;
        let first = docs.first().copied().unwrap_or_default();
        let from = self.found.partition_point(|doc| *doc < first);
        for &doc in &self.found[from..] {
            if place == docs.len() {
                break;
            }
            place += docs[place..]
                .iter()
                .take_while(|other| **other < doc)
                .count();
            if docs.get(place) == Some(&doc) {
                bits[place / 64] |= 1 << (place % 64);
            }
        }
        bits
    }
}

/// Adds `docs`, all of them in the last block [`mark`] saw, to the buckets of `agg`; false for another aggregation.
pub fn collect(
    agg: &Agg,
    plan: &Plan,
    reader: &mut Reader,
    state: &mut State,
    docs: &[DocId],
) -> bool {
    if let (AggKind::Adjacency(matrix), State::Buckets(buckets)) = (&agg.kind, &mut *state) {
        shared(agg, matrix, plan, reader, buckets, docs);
        return true;
    }
    let State::Ranges(buckets) = state else {
        return false;
    };
    let of = |test: &dyn Fn(DocId) -> bool| -> Vec<DocId> {
        docs.iter().copied().filter(|doc| test(*doc)).collect()
    };
    let groups: Vec<Vec<DocId>> = match &agg.kind {
        AggKind::Global => vec![docs.to_vec()],
        // Every document has an `_id`, which no column holds.
        AggKind::Missing if plan.missing.is_some() || plan.path == "_id" => vec![Vec::new()],
        AggKind::Missing => vec![of(&|doc| !reader.columns.any(doc, &Test::Exists))],
        AggKind::Filter(_) | AggKind::Filters(_) => {
            let matching = &reader.matching;
            let mut groups: Vec<_> = matching.iter().map(|one| of(&|doc| one.has(doc))).collect();
            if groups.len() < buckets.len() {
                groups.push(of(&|doc| !matching.iter().any(|one| one.has(doc))));
            }
            groups
        }
        _ => return false,
    };
    for (bucket, group) in buckets.iter_mut().zip(groups) {
        add(agg, plan, reader, bucket, &group);
    }
    true
}

/// Adds `docs` to `bucket`, one of `agg`.
fn add(agg: &Agg, plan: &Plan, reader: &mut Reader, bucket: &mut Bucket, docs: &[DocId]) {
    if docs.is_empty() {
        return;
    }
    bucket.count += u64::try_from(docs.len()).unwrap_or(u64::MAX);
    block::collect(
        &agg.subs,
        &plan.subs,
        &mut reader.subs,
        &mut bucket.subs,
        docs,
    );
}

/// Adds `docs` to the buckets of the filters of `matrix` that match them, and of each two that do.
fn shared(
    agg: &Agg,
    matrix: &Matrix,
    plan: &Plan,
    reader: &mut Reader,
    buckets: &mut Keyed,
    docs: &[DocId],
) {
    let each: Vec<Vec<u64>> = reader.matching.iter().map(|one| one.bits(docs)).collect();
    for (one, other) in matrix.pairs() {
        let both =
            |place: usize| each[one][place] & other.map_or(u64::MAX, |other| each[other][place]);
        let count: u32 = (0..each[one].len())
            .map(|place| both(place).count_ones())
            .sum();
        if count == 0 {
            continue;
        }
        let key = Key::Text(matrix.key((one, other)).into());
        let bucket = buckets.bucket(key, || Bucket::new(&agg.subs, true));
        if agg.subs.is_empty() {
            bucket.count += u64::from(count);
            continue;
        }
        let is_in = |place: usize| both(place / 64) >> (place % 64) & 1 == 1;
        let group = docs.iter().enumerate().filter(|(place, _)| is_in(*place));
        let group: Vec<DocId> = group.map(|(_, doc)| *doc).collect();
        add(agg, plan, reader, bucket, &group);
    }
}

#[cfg(test)]
mod tests;
