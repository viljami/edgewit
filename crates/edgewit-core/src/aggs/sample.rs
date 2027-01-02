//! `sampler` and `diversified_sampler`: the aggregations inside get the best `shard_size` documents of the bucket above
//! on each shard, the second one with only so many of them for each value of a field. The best are known once the
//! search has run: until then a shard keeps where they are and their scores ([`Sample`]), and then gives them to the
//! aggregations inside ([`settle`]).
//! <https://docs.opensearch.org/3.10/aggregations/bucket/sampler/>
//! <https://docs.opensearch.org/3.10/aggregations/bucket/diversified-sampler/>

use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

use tantivy::{DocId, Score, SegmentOrdinal};

use super::{
    Agg,
    body::{mistyped, refused, text, unknown},
    finish::Shard,
    grid::whole,
    nested::is_apart,
    objects::{Level, places::Finder},
    plan::Plan,
    reader::Reader,
    request::{AggKind, Order},
    state::State,
    values::{Key, Typed, to_i64},
};
use crate::{
    breaker,
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node},
    stop,
};

pub(super) const NAME: &str = "sampler";
pub(super) const DIVERSIFIED: &str = "diversified_sampler";

/// OpenSearch's default `shard_size`.
const SIZE: usize = 100;
/// The least documents held before the best are chosen among them, so that a small sample is not sorted all the time.
const HELD: usize = 512;
/// In so many buckets of a `terms`, those with the most documents, samples are looked at in any case.
const LEADING: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sampler {
    size: usize,
    /// How many documents of one value of the field may be in it, for a `diversified_sampler`.
    pub each: Option<usize>,
    hint: Option<String>,
}

impl Sampler {
    /// Refuses what OpenSearch refuses once it has the index.
    ///
    /// # Errors
    ///
    /// Its `aggregation_execution_exception` for a sampler with nothing inside, and `illegal_argument_exception`.
    pub fn check(&self, subs: &[Agg]) -> Result<(), IndexError> {
        if subs.is_empty() {
            return Err(IndexError::of(
                ErrorKind::AggregationExecutionException,
                "Sampler aggregation must be used with child aggregations.",
            ));
        }
        if let Some(hint) = &self.hint
            && !["map", "bytes_hash", "global_ordinals"].contains(&hint.as_str())
        {
            return Err(IndexError::illegal_argument(format!(
                "Unknown `execution_hint`: [{hint}], expected any of [map, bytes_hash, global_ordinals]"
            )));
        }
        if self.size == 0 {
            return Err(IndexError::illegal_argument(
                "numHits must be > 0; please use TotalHitCountCollectorManager if you just need the total hit count",
            ));
        }
        Ok(())
    }
}

/// The aggregation of type `kind` called `name` with the body `node`, or `None` when it is no `sampler`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for a body that is no object and for any parameter but `shard_size`.
pub fn parse(kind: &str, name: &str, node: &Node) -> Result<Option<AggKind>, IndexError> {
    if kind != NAME {
        return Ok(None);
    }
    let Some(fields) = node.fields() else {
        let token = node.token();
        let why =
            format!("Expected [START_OBJECT] under [{kind}], but got a [{token}] in [{name}]");
        return Err(IndexError::parsing(why, node.pos));
    };
    let mut size = SIZE;
    for field in fields {
        match &field.value.kind {
            Kind::Number(number) if field.name == "shard_size" => {
                let number = to_i64(number.as_f64().unwrap_or_default());
                size = usize::try_from(number).unwrap_or(0);
            }
            _ => {
                let what = &field.name;
                let why = format!("Unsupported property \"{what}\" for aggregation \"{name}");
                return Err(IndexError::parsing(why, field.value.pos));
            }
        }
    }
    Ok(Some(AggKind::Sampler(Sampler {
        size,
        each: None,
        hint: None,
    })))
}

/// The parameters in `fields` of the `diversified_sampler` that is `called` so.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown or invalid one.
pub(super) fn diversified(called: &str, fields: &[&Field]) -> Result<AggKind, IndexError> {
    let (mut size, mut each, mut hint) = (SIZE, 1, None);
    let count = |field: &Field, what: &str| {
        let refused = |cause| refused(DIVERSIFIED, field, field.value.pos, cause);
        let count = whole(field).ok_or_else(|| mistyped(DIVERSIFIED, field))?;
        let count = count.map_err(refused)?;
        usize::try_from(count).map_err(|_| {
            refused(IndexError::illegal_argument(format!(
                "[{what}] must be greater than or equal to 0. Found [{count}] in [{called}]"
            )))
        })
    };
    for field in fields {
        match field.name.as_str() {
            "shard_size" => size = count(field, "shardSize")?,
            "max_docs_per_value" => each = count(field, "maxDocsPerValue")?,
            "execution_hint" => hint = Some(text(DIVERSIFIED, field)?),
            _ => return Err(unknown(DIVERSIFIED, field)),
        }
    }
    let each = Some(each);
    Ok(AggKind::Sampler(Sampler { size, each, hint }))
}

/// Whether one of `aggs`, at any depth, is a sampler.
#[must_use]
pub fn is_in(aggs: &[Agg]) -> bool {
    aggs.iter()
        .any(|agg| matches!(agg.kind, AggKind::Sampler(_)) || is_in(&agg.subs))
}

/// The matches in a block of a segment, with their scores.
#[derive(Debug)]
pub struct Scored {
    pub docs: Vec<DocId>,
    pub scores: Vec<Score>,
    /// Where the documents of the segment start in the order they were written in.
    pub base: u64,
}

/// Gives the samplers of `readers`, those of `aggs`, the scores of the next block.
pub fn mark(aggs: &[Agg], readers: &mut [Reader], scored: &Arc<Scored>) {
    for (agg, reader) in aggs.iter().zip(readers) {
        if matches!(agg.kind, AggKind::Sampler(_)) {
            reader.scored = Some(Arc::clone(scored));
        } else if !is_apart(&agg.kind) {
            mark(&agg.subs, &mut reader.subs, scored);
        }
    }
}

/// One document that may be in a sample.
#[derive(Debug, Clone)]
struct Pick {
    score: Score,
    /// Its place in the order the shard's documents were written in.
    at: u64,
    segment: SegmentOrdinal,
    doc: DocId,
    /// The place among the objects of `doc` of the one that it is, when the sampler runs on objects.
    object: Option<usize>,
    /// Its value of the field of a `diversified_sampler`.
    key: Option<Key>,
}

/// The score of a document, its place in the order they were written in, and that of an object in it.
type Rank = (Score, u64, Option<usize>);

impl Pick {
    fn rank(&self) -> Rank {
        (self.score, self.at, self.object)
    }
}

/// The best documents of a bucket so far, and others.
#[derive(Debug, Clone, Default)]
pub struct Sample {
    picks: Vec<Pick>,
    /// The last of the best, once there are as many as the sample takes.
    last: Option<Rank>,
    /// The most documents held at once.
    most: usize,
    /// Whether a document has several values of the field of a `diversified_sampler`.
    is_ambiguous: bool,
}

/// The better score first, then the document that was written first.
fn better(a: Rank, b: Rank) -> Ordering {
    let places = (a.1, a.2).cmp(&(b.1, b.2));
    b.0.total_cmp(&a.0).then(places)
}

impl Sample {
    fn add(&mut self, asked: &Sampler, pick: Pick) {
        if self.picks.len() == self.most {
            self.most += 1;
            breaker::grew(size_of::<Pick>());
        }
        self.picks.push(pick);
        if self.picks.len() >= asked.size.saturating_mul(2).max(HELD) {
            self.choose(asked);
        }
    }

    /// Keeps the best documents only, the best first.
    fn choose(&mut self, asked: &Sampler) {
        self.picks
            .sort_unstable_by(|a, b| better(a.rank(), b.rank()));
        if let Some(each) = asked.each {
            let mut counts: BTreeMap<Option<Key>, usize> = BTreeMap::new();
            self.picks.retain(|pick| {
                let count = counts.entry(pick.key.clone()).or_default();
                *count += 1;
                *count <= each
            });
        }
        self.picks.truncate(asked.size);
        let is_full = self.picks.len() == asked.size;
        let last = self.picks.last().filter(|_| is_full);
        self.last = last.map(Pick::rank);
    }

    /// Adds what was found for another bucket that is now one with this.
    pub(super) fn merge(&mut self, other: Self, agg: &Agg) {
        if let AggKind::Sampler(asked) = &agg.kind {
            self.is_ambiguous |= other.is_ambiguous;
            for pick in other.picks {
                self.add(asked, pick);
            }
        }
    }
}

/// Adds `docs`, all of them in the last block [`mark`] saw, to `sample`.
pub(super) fn collect(
    asked: &Sampler,
    plan: &Plan,
    reader: &mut Reader,
    sample: &mut Sample,
    docs: &[DocId],
) {
    let is_missing = plan.typed == Typed::Unmapped && plan.missing.is_none();
    let Some(scored) = reader.scored.clone() else {
        return;
    };
    if asked.each.is_some() && is_missing {
        return;
    }
    let level = reader.level.clone();
    let mut finder = level.as_deref().map(Finder::new);
    let segment = level.as_deref().map_or(reader.segment, Level::of_documents);
    let mut from = 0;
    for &at in docs {
        let found = finder.as_mut().map(|finder| finder.find(at));
        let (doc, object) = match found {
            None => (at, None),
            Some(Some((doc, object))) => (doc, Some(object)),
            Some(None) => continue,
        };
        from += scored.docs[from..].partition_point(|other| *other < doc);
        let Some(&score) = scored.scores.get(from) else {
            return;
        };
        let written = scored.base + u64::from(doc);
        if let Some(last) = sample.last
            && better((score, written, object), last) == Ordering::Greater
        {
            continue;
        }
        let mut key = None;
        if asked.each.is_some() {
            reader.read_values(plan, at);
            if reader.values.len() > 1 {
                sample.is_ambiguous = true;
                return;
            }
            // OpenSearch compares fractions as whole numbers.
            key = reader.values.first().map(|value| match value.key() {
                Key::Double(number) => Key::Long(to_i64(number.trunc())),
                key => key,
            });
        }
        sample.add(
            asked,
            Pick {
                score,
                at: written,
                segment,
                doc,
                object,
                key,
            },
        );
    }
}

/// Runs the aggregations inside the samplers of `aggs` on the best documents, and puts what they find in `states`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a document with several values of the field of a `diversified_sampler`,
/// and those of the aggregations inside.
pub fn settle(
    aggs: &[Agg],
    plans: &[Plan],
    states: &mut [State],
    shard: &Shard<'_>,
) -> Result<(), IndexError> {
    if !is_in(aggs) {
        return Ok(());
    }
    sampled(aggs, plans, states, (shard, ""))
}

/// [`settle`] on the objects at a path, or on the documents when it is empty.
fn sampled(
    aggs: &[Agg],
    plans: &[Plan],
    states: &mut [State],
    (shard, scope): (&Shard<'_>, &str),
) -> Result<(), IndexError> {
    stop::check()?;
    for ((agg, plan), state) in aggs.iter().zip(plans).zip(states) {
        if let (AggKind::Sampler(asked), State::Sample(sample)) = (&agg.kind, &mut *state) {
            if sample.is_ambiguous {
                return Err(IndexError::illegal_argument(
                    "Sample diversifying key must be a single valued-field",
                ));
            }
            sample.choose(asked);
            let picks = std::mem::take(&mut sample.picks);
            *state = State::Ranges(vec![run::run((agg, plan), picks, shard, scope)?]);
        } else {
            let scope = plan.target.as_deref().unwrap_or(scope);
            let leading = leading(agg, state);
            for (place, bucket) in state.buckets_mut().enumerate() {
                if leading.as_ref().is_some_and(|all| !all.contains(&place)) {
                    empty(&mut bucket.subs);
                }
                sampled(&agg.subs, &plan.subs, &mut bucket.subs, (shard, scope))?;
            }
        }
    }
    Ok(())
}

/// The places of the buckets of `agg`, a `terms`, that can be among those shown once the shards' are together; `None`
/// when any can. OpenSearch has samples in the first `size * 1.5 + 10` of a shard, and leaves the other buckets out.
fn leading(agg: &Agg, state: &State) -> Option<HashSet<usize>> {
    let (AggKind::Terms { size, order, .. }, State::Buckets(buckets)) = (&agg.kind, state) else {
        return None;
    };
    let &[Order::Count { ascending: false }, ref ties @ ..] = &order[..] else {
        return None;
    };
    let is_reversed = match ties {
        [] => false,
        [Order::Key { ascending }] => !ascending,
        _ => return None,
    };
    let kept = size.saturating_mul(10).max(LEADING);
    if buckets.len() <= kept {
        return None;
    }
    let counts: Vec<u64> = buckets.iter().map(|(_, bucket)| bucket.count).collect();
    let mut rows: Vec<_> = buckets.places().zip(counts).collect();
    rows.select_nth_unstable_by(kept, |((a, _), x), ((b, _), y)| {
        let ties = if is_reversed { b.cmp(a) } else { a.cmp(b) };
        y.cmp(x).then(ties)
    });
    Some(rows[..kept].iter().map(|((_, place), _)| *place).collect())
}

/// Takes the documents out of the samples in `states`.
fn empty(states: &mut [State]) {
    for state in states {
        if let State::Sample(sample) = state {
            sample.picks.clear();
        } else {
            for bucket in state.buckets_mut() {
                empty(&mut bucket.subs);
            }
        }
    }
}

mod run;

#[cfg(test)]
mod tests;
