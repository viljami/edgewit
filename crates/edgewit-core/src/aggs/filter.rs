//! The buckets a query or a missing value makes: `filter`, `filters`, `adjacency_matrix`, `missing` and `global`. The queries run beside
//! the search's own: for each block of matches, [`mark`] finds the documents of the block that each query matches, and
//! [`collect`] adds those of a bucket above to the buckets here.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/filter/>
//! <https://docs.opensearch.org/3.10/aggregations/bucket/missing/>
//! <https://docs.opensearch.org/3.10/aggregations/bucket/global/>

use std::sync::Arc;

use tantivy::{
    DocId, SegmentReader,
    query::{EnableScoring, Scorer, Weight},
};

use super::{
    adjacency::{self, Matrix},
    block,
    keyed::Keyed,
    marks::{self, Marks, Places},
    nested::is_apart,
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
        nested::aligned::objects::Asked,
        query::{self, Query},
        uncreated,
    },
    stop,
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
            let weight = clauses::compile(query, &ctx.unscored())
                .map_err(uncreated::bare)?
                .weight(EnableScoring::disabled_from_searcher(ctx.searcher))
                .map_err(std::io::Error::other)?;
            weights.push(weight);
        }
        if !is_apart(&agg.kind) {
            weights.extend(compile(&agg.subs, ctx)?);
        }
    }
    Ok(weights)
}

/// One query over a segment.
pub enum Matching {
    Documents(Box<dyn Scorer>),
    /// On the objects of a `nested` field, by their columns.
    Objects(Asked),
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
                let scorer = weight.scorer(segment, 1.0)?;
                Ok(Matching::Documents(scorer))
            })
            .collect::<tantivy::Result<_>>()?;
        if !is_apart(&agg.kind) {
            open(&agg.subs, &mut reader.subs, weights, segment)?;
        }
    }
    Ok(())
}

/// Finds which of `docs`, the next block in order, the queries of `readers` match; not of all once the search is late.
pub fn mark(aggs: &[Agg], readers: &mut [Reader], docs: &[DocId]) {
    if aggs.iter().any(is_marked) {
        mark_block(aggs, readers, &Arc::from(docs));
    }
}

/// Whether `agg`, or an aggregation inside that sees the same documents, looks at [`Marks`]. The others need no copy of the
/// block.
fn is_marked(agg: &Agg) -> bool {
    let is_own = matches!(
        agg.kind,
        AggKind::Filter(_)
            | AggKind::Filters(_)
            | AggKind::Adjacency(_)
            | AggKind::Range { .. }
            | AggKind::IpRange(_)
            | AggKind::GeoDistance(_)
    );
    is_own || !is_apart(&agg.kind) && agg.subs.iter().any(is_marked)
}

fn mark_block(aggs: &[Agg], readers: &mut [Reader], block: &Arc<[DocId]>) {
    for (agg, reader) in aggs.iter().zip(readers) {
        let mut met = Vec::with_capacity(reader.matching.len());
        for query in &mut reader.matching {
            if stop::now() {
                return;
            }
            met.push(marks::bits(block, |doc| query.has(doc)));
        }
        reader.marks = Marks::new(block, met);
        if !is_apart(&agg.kind) {
            mark_block(&agg.subs, &mut reader.subs, block);
        }
    }
}

impl Matching {
    /// Whether it matches `doc`, which comes after those asked before.
    fn has(&mut self, doc: DocId) -> bool {
        match self {
            Self::Documents(scorer) => {
                let at = scorer.doc();
                at == doc || at < doc && scorer.seek(doc) == doc
            }
            Self::Objects(asked) => asked.has(doc),
        }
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
        AggKind::Missing if plan.computed.is_some() => {
            let mut without = docs.to_vec();
            without.retain(|doc| {
                reader.read_values(plan, *doc);
                reader.values.is_empty()
            });
            vec![without]
        }
        AggKind::Missing => vec![of(&|doc| !reader.columns.any(doc, &Test::Exists))],
        AggKind::Filter(_) | AggKind::Filters(_) => {
            marks::share(agg, plan, reader, buckets, docs);
            return true;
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
    let Some(here) = reader.marks.places(docs) else {
        return;
    };
    let marks = std::mem::take(&mut reader.marks);
    let each = marks.each(&here);
    let counts: Vec<usize> = each.iter().map(Places::count).collect();
    let (segment, count) = (reader.segment, matrix.pairs().count());
    for (slot, (one, other)) in matrix.pairs().enumerate() {
        let shared = other.map_or(counts[one], |other| each[one].shared(&each[other]));
        if shared == 0 {
            continue;
        }
        let key = || Key::Text(matrix.key((one, other)).into());
        let bucket = buckets.slot(segment, count, slot, key, || Bucket::new(&agg.subs, true));
        bucket.count += u64::try_from(shared).unwrap_or(u64::MAX);
        if !agg.subs.is_empty() {
            if stop::now() {
                break;
            }
            let both = other.map(|other| each[one].and(&each[other]));
            let docs = marks.docs(both.as_ref().unwrap_or(&each[one]));
            let (subs, plans, readers) = (&agg.subs, &plan.subs, &mut reader.subs);
            block::collect(subs, plans, readers, &mut bucket.subs, &docs);
        }
    }
    reader.marks = marks;
}

#[cfg(test)]
mod tests;
