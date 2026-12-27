//! What an aggregation has seen: running sums, digests, distinct values and buckets. Each shard fills its own
//! states, and the response reduces them into fresh ones in shard order, as OpenSearch's coordinating node does, so
//! sums and percentiles round as OpenSearch's.

use tantivy::DocId;

use super::{
    auto_dates, digests,
    distinct::Distinct,
    hdr::Hdr,
    histogram::{
        keys::{self, Grid, goes_on},
        limits::Span,
    },
    joined,
    kahan::Kahan,
    keyed::Keyed,
    matrix,
    plan::Plan,
    points::Points,
    reader::Reader,
    request::{Agg, AggKind, Sketch},
    sample::Sample,
    significant,
    tdigest::Digest,
    values::{Key, Typed, Val, to_f64},
    varied::Clusters,
    weighted::Weighted,
};
use crate::{
    breaker,
    search::{hybrid::gathered::Legs, suggest},
    sketch::Stored,
};

/// The state of one aggregation.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum State {
    /// The metrics of [`super::request::Metric`]: values seen, their sum, minimum and maximum.
    Stats {
        count: u64,
        sum: Kahan,
        min: f64,
        max: f64,
        /// The sum of squares, kept only for `extended_stats`.
        #[serde(default)]
        squares: Option<Kahan>,
    },
    /// One digest per shard.
    Percentiles(Vec<Digest>),
    Cardinality(Distinct),
    /// `terms`, `histogram` and `date_histogram`.
    Buckets(Keyed),
    /// The buckets of a `range` or `filters`, or the one of an aggregation that has one ([`AggKind::is_single`]).
    Ranges(Vec<Bucket>),
    /// A pipeline aggregation, which collects nothing: it is computed from its siblings when buckets render.
    Empty,
    /// `weighted_avg`.
    Weighted(Weighted),
    /// `geo_bounds` and `geo_centroid`.
    Points(Box<Points>),
    /// No aggregation: what the shard suggests, which travels beside their states ([`crate::search::partial`]).
    Suggested(Vec<Vec<suggest::Entry>>),
    /// The same of its `completion` suggestions, when there are any.
    Completed(Vec<Vec<suggest::Completed>>),
    /// And what the shard's part of the search took, as JSON, when the request has `profile`.
    Profiled(String),
    /// `auto_date_histogram`.
    Auto(Box<auto_dates::Found>),
    /// `variable_width_histogram`.
    Varied(Box<Clusters>),
    /// `significant_terms`.
    Significant(Box<significant::Found>),
    /// No aggregation: what each query of a `hybrid` kept, which travels as [`State::Suggested`] does. Whatever travels
    /// comes before the two that do not, or postcard counts the kinds differently on both sides.
    Legs(Legs),
    /// `percentiles` and `percentile_ranks` with `hdr`.
    Hdr(Box<Hdr>),
    /// `matrix_stats`.
    Matrix(Box<matrix::Seen>),
    /// A sampler while the search runs. What a shard sends is its bucket, as [`State::Ranges`].
    #[serde(skip)]
    Sample(Box<Sample>),
    /// The same of a `children` or `parent`.
    #[serde(skip)]
    Joined(joined::Found),
}

/// A bucket: its document count and the states of the aggregations nested in it.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Bucket {
    pub count: u64,
    pub subs: Vec<State>,
}

impl Bucket {
    #[must_use]
    pub fn new(aggs: &[Agg], shard: bool) -> Self {
        Self {
            count: 0,
            subs: State::all(aggs, shard),
        }
    }
}

impl State {
    /// Empty states for `aggs`: a shard's, which digests values, or a reduction's.
    #[must_use]
    pub fn all(aggs: &[Agg], shard: bool) -> Vec<Self> {
        breaker::grew(size_of::<Self>() * aggs.len());
        aggs.iter().map(|agg| Self::new(agg, shard)).collect()
    }

    fn new(agg: &Agg, shard: bool) -> Self {
        match &agg.kind {
            AggKind::Metric(metric) => Self::Stats {
                count: 0,
                sum: Kahan::default(),
                min: f64::INFINITY,
                max: f64::NEG_INFINITY,
                squares: (*metric == super::request::Metric::ExtendedStats).then(Kahan::default),
            },
            AggKind::Percentiles {
                sketch: Sketch::Hdr(digits),
                ..
            } => {
                breaker::grew(size_of::<Hdr>());
                Self::Hdr(Box::new(Hdr::new(*digits)))
            }
            AggKind::Percentiles {
                sketch: Sketch::Digest(compression),
                ..
            }
            | AggKind::MedianAbsoluteDeviation { compression } => Self::Percentiles(if shard {
                breaker::grew(size_of::<Digest>());
                vec![Digest::new(*compression)]
            } else {
                Vec::new()
            }),
            AggKind::WeightedAvg(_) => Self::Weighted(Weighted::default()),
            AggKind::Matrix(_) => Self::Matrix(Box::default()),
            AggKind::GeoBounds { .. } | AggKind::GeoCentroid => {
                breaker::grew(size_of::<Points>());
                Self::Points(Box::default())
            }
            AggKind::Cardinality { precision } => Self::Cardinality(Distinct::new(*precision)),
            // `top_hits` never reaches the engine (`top_hits::strip`).
            AggKind::TopHits(_) => Self::Cardinality(Distinct::new(0)),
            // A composite collects through the chain beside it (`composite::expand`).
            AggKind::Pipeline(_) | AggKind::Composite(_) => Self::Empty,
            AggKind::Terms { .. }
            | AggKind::Histogram { .. }
            | AggKind::DateHistogram { .. }
            | AggKind::Grid(_)
            | AggKind::RareTerms(_)
            | AggKind::Adjacency(_) => Self::Buckets(Keyed::default()),
            AggKind::AutoDates(asked) => Self::Auto(Box::new(auto_dates::Found::new(asked))),
            AggKind::Varied(_) => Self::Varied(Box::default()),
            AggKind::Significant(_) => Self::Significant(Box::default()),
            AggKind::Sampler(_) if shard => Self::Sample(Box::default()),
            AggKind::Joined(_) if shard => Self::Joined(joined::Found::default()),
            AggKind::Filter(_)
            | AggKind::Sampler(_)
            | AggKind::Joined(_)
            | AggKind::Missing
            | AggKind::Global
            | AggKind::Nested(_)
            | AggKind::ReverseNested(_) => Self::ranges(1, agg, shard),
            AggKind::Filters(filters) => {
                let buckets = filters.filters.len() + usize::from(filters.other.is_some());
                Self::ranges(buckets, agg, shard)
            }
            AggKind::Range { ranges, .. } => Self::ranges(ranges.len(), agg, shard),
            AggKind::IpRange(ranges) => Self::ranges(ranges.ranges.len(), agg, shard),
            AggKind::GeoDistance(rings) => Self::ranges(rings.rings.len(), agg, shard),
        }
    }

    /// `count` empty buckets of `agg`; none once the search is past the memory limit and about to fail, because each may
    /// hold as many again.
    fn ranges(count: usize, agg: &Agg, shard: bool) -> Self {
        breaker::grew(count * size_of::<Bucket>());
        let count = if breaker::tripped() { 0 } else { count };
        let buckets = (0..count).map(|_| Bucket::new(&agg.subs, shard));
        Self::Ranges(buckets.collect())
    }

    /// Whether `states`, a shard's, hold one for each of `aggs`. A node of an older release leaves out those it knows
    /// no state for.
    #[must_use]
    pub fn fit(states: &[Self], aggs: &[Agg]) -> bool {
        states.len() == aggs.len()
            && states.iter().zip(aggs).all(|(state, agg)| {
                let mut buckets = state.buckets();
                buckets.all(|bucket| Self::fit(&bucket.subs, &agg.subs))
            })
    }

    /// Its buckets, if it has any.
    #[must_use]
    pub fn buckets(&self) -> Box<dyn Iterator<Item = &Bucket> + '_> {
        match self {
            Self::Buckets(buckets) => Box::new(buckets.iter().map(|(_, bucket)| bucket)),
            Self::Ranges(buckets) => Box::new(buckets.iter()),
            Self::Auto(found) => Box::new(found.buckets.iter().map(|(_, bucket)| bucket)),
            Self::Varied(found) => Box::new(found.all.iter().map(|one| &one.bucket)),
            Self::Significant(found) => Box::new(found.buckets.iter().map(|(_, bucket)| bucket)),
            _ => Box::new(std::iter::empty()),
        }
    }

    /// The same to change.
    pub fn buckets_mut(&mut self) -> Box<dyn Iterator<Item = &mut Bucket> + '_> {
        match self {
            Self::Buckets(buckets) => Box::new(buckets.iter_mut()),
            Self::Ranges(buckets) => Box::new(buckets.iter_mut()),
            Self::Auto(found) => Box::new(found.buckets.iter_mut()),
            Self::Varied(found) => Box::new(found.all.iter_mut().map(|one| &mut one.bucket)),
            Self::Significant(found) => Box::new(found.buckets.iter_mut()),
            _ => Box::new(std::iter::empty()),
        }
    }

    /// Adds `other`, a shard's state of the same aggregation, as OpenSearch's reduce does.
    pub fn merge(&mut self, other: Self, agg: &Agg) {
        match (self, other) {
            (
                Self::Stats {
                    count,
                    sum,
                    min,
                    max,
                    squares,
                },
                Self::Stats {
                    count: n,
                    sum: s,
                    min: lo,
                    max: hi,
                    squares: more,
                },
            ) => {
                if let (Some(squares), Some(more)) = (squares, more) {
                    squares.add(more.value);
                }
                *count += n;
                sum.add(s.value);
                *min = min.min(lo);
                *max = max.max(hi);
            }
            (Self::Percentiles(digests), Self::Percentiles(more)) => {
                breaker::grew(more.iter().map(Digest::kept_bytes).sum());
                digests.extend(more);
            }
            (Self::Hdr(histogram), Self::Hdr(more)) => histogram.merge(*more),
            (Self::Cardinality(distinct), Self::Cardinality(more)) => distinct.merge(more),
            (Self::Weighted(weighted), Self::Weighted(more)) => weighted.merge(&more),
            (Self::Matrix(seen), Self::Matrix(more)) => seen.merge(*more),
            (Self::Points(points), Self::Points(more)) => points.merge(&more),
            (Self::Auto(found), Self::Auto(more)) => found.merge(*more, agg),
            (Self::Varied(found), Self::Varied(more)) => found.merge(*more, agg),
            (Self::Joined(found), Self::Joined(more)) => found.merge(more),
            (Self::Sample(sample), Self::Sample(more)) => sample.merge(*more, agg),
            (Self::Significant(found), Self::Significant(more)) => found.merge(*more, agg),
            (Self::Buckets(buckets), Self::Buckets(mut more)) => {
                buckets.leaves.merge(std::mem::take(&mut more.leaves));
                for (key, bucket) in more.into_sorted() {
                    if breaker::tripped() {
                        return;
                    }
                    buckets.add(key, bucket, agg);
                }
            }
            (Self::Ranges(buckets), Self::Ranges(more)) => {
                for (bucket, other) in buckets.iter_mut().zip(more) {
                    bucket.merge(other, agg);
                }
            }
            _ => {}
        }
    }
}

impl Bucket {
    pub(super) fn merge(&mut self, other: Self, agg: &Agg) {
        self.count += other.count;
        for ((state, other), sub) in self.subs.iter_mut().zip(other.subs).zip(&agg.subs) {
            state.merge(other, sub);
        }
    }
}

/// Adds document `doc` of a segment, read through `readers`, to the `states` of `aggs`.
pub fn collect(
    aggs: &[Agg],
    plans: &[Plan],
    readers: &mut [Reader],
    states: &mut [State],
    doc: DocId,
) {
    for (((agg, plan), reader), state) in aggs.iter().zip(plans).zip(readers).zip(states) {
        collect_doc(agg, plan, reader, state, doc);
    }
}

/// Adds document `doc` to the state of one aggregation.
pub fn collect_doc(agg: &Agg, plan: &Plan, reader: &mut Reader, state: &mut State, doc: DocId) {
    if breaker::tripped()
        || super::block::own_buckets(agg, plan, reader, state, &[doc])
        || super::objects::collect(agg, plan, reader, state, &[doc])
        || super::filter::collect(agg, plan, reader, state, &[doc])
    {
        return;
    }
    if let State::Buckets(buckets) = state
        && reader.read_slots(plan, doc)
    {
        let slots = std::mem::take(&mut reader.slots);
        for &(slot, raw) in &slots {
            if !plan.hard.is_open() && bucket_key(agg, plan.hard, &Val::Int(raw)).is_none() {
                continue;
            }
            let bucket = buckets.slot(
                reader.segment,
                reader.slot_count(),
                slot,
                || reader.key(agg, raw),
                || Bucket::new(&agg.subs, true),
            );
            bucket.count += 1;
            collect(
                &agg.subs,
                &plan.subs,
                &mut reader.subs,
                &mut bucket.subs,
                doc,
            );
        }
        reader.slots = slots;
        return;
    }
    reader.read_values(plan, doc);
    let values = std::mem::take(&mut reader.values);
    collect_one(agg, plan, reader, state, &values, doc);
    reader.values = values;
}

fn collect_one(
    agg: &Agg,
    plan: &Plan,
    reader: &mut Reader,
    state: &mut State,
    values: &[Val],
    doc: DocId,
) {
    match state {
        State::Stats {
            count,
            sum,
            min,
            max,
            squares,
        } => {
            for value in values {
                *count += 1;
                if let Some(x) = value.number() {
                    sum.add(x);
                    if let Some(squares) = squares {
                        squares.add(x * x);
                    }
                    *min = min.min(x);
                    *max = max.max(x);
                }
            }
        }
        State::Percentiles(digests) => {
            if let Some(digest) = digests.last_mut() {
                for x in values.iter().filter_map(Val::number) {
                    digest.add(x, 1.0);
                }
            }
        }
        State::Hdr(histogram) => {
            for x in values.iter().filter_map(Val::number) {
                digests::count(histogram, x);
            }
        }
        State::Cardinality(distinct) => {
            for value in values {
                match value {
                    Val::Text(text) if plan.typed == Typed::Sketch => {
                        if let Some(sketch) = Stored::of_text(text) {
                            distinct.add(sketch);
                        }
                    }
                    _ => distinct.insert(value.key()),
                }
            }
        }
        State::Buckets(buckets) => {
            keys::each(agg, plan, values, |key| {
                let bucket = buckets.bucket(key, || Bucket::new(&agg.subs, true));
                bucket.count += 1;
                collect(
                    &agg.subs,
                    &plan.subs,
                    &mut reader.subs,
                    &mut bucket.subs,
                    doc,
                );
                goes_on()
            });
        }
        State::Empty
        | State::Suggested(_)
        | State::Completed(_)
        | State::Profiled(_)
        | State::Auto(_)
        | State::Varied(_)
        | State::Significant(_)
        | State::Sample(_)
        | State::Joined(_)
        | State::Legs(_) => {}
        State::Weighted(weighted) => {
            if let (Some(weights), Some(plan)) = (reader.subs.first_mut(), plan.subs.first()) {
                weights.read_values(plan, doc);
                weighted.add(values, &weights.values);
            }
        }
        State::Matrix(seen) => {
            if let AggKind::Matrix(matrix) = &agg.kind {
                seen.see(matrix, &plan.subs, &mut reader.subs, doc);
            }
        }
        State::Points(points) => {
            for value in values {
                points.see(value);
            }
        }
        State::Ranges(buckets) => {
            for (place, bucket) in buckets.iter_mut().enumerate() {
                if reader.takes(agg, plan, place, values) {
                    bucket.count += 1;
                    collect(
                        &agg.subs,
                        &plan.subs,
                        &mut reader.subs,
                        &mut bucket.subs,
                        doc,
                    );
                }
            }
        }
    }
}

/// The bucket a value falls in, if it is one of those in `hard`.
#[must_use]
pub fn bucket_key(agg: &Agg, hard: Span, value: &Val) -> Option<Key> {
    match &agg.kind {
        _ if *value == Val::Nothing => Some(Key::Nothing),
        AggKind::Histogram {
            interval, offset, ..
        } => {
            let grid = Grid {
                interval: *interval,
                offset: *offset,
            };
            let index = grid.index(value.number()?);
            // OpenSearch leaves the offset out here.
            let start = index * interval;
            let is_in =
                hard.min.is_none_or(|min| start >= min) && hard.max.is_none_or(|max| start <= max);
            is_in.then(|| Key::Double(grid.key(index)))
        }
        AggKind::DateHistogram { .. } => {
            let start = agg.kind.rounding()?.round(value.millis()?);
            let at = to_f64(start);
            // OpenSearch leaves out the interval of the last bound, but not from ranges.
            let is_in = hard.min.is_none_or(|min| at >= min) && hard.max.is_none_or(|max| at < max);
            is_in.then_some(Key::Long(start))
        }
        _ => Some(value.key()),
    }
}

/// An empty bucket for the gaps of a histogram.
#[must_use]
pub fn empty(aggs: &[Agg]) -> Bucket {
    Bucket::new(aggs, false)
}

#[cfg(test)]
mod tests;
