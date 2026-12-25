//! `variable_width_histogram`: buckets of numbers that lie close together, no more than asked for. A shard keeps its
//! first numbers apart, then sorts them into clusters, and puts each later one into the nearest cluster or into a new
//! one of its own; reducing the shards joins the clusters nearest to each other ([`reduce`]).
//! <https://docs.opensearch.org/3.10/aggregations/bucket/variable-width-histogram/>

use tantivy::DocId;

use super::{
    block,
    body::{mistyped, refused, unknown},
    grid::whole,
    plan::Plan,
    reader::Reader,
    request::{Agg, AggKind},
    state::Bucket,
    values::to_f64,
    zone::Zone,
};
use crate::{breaker, error::IndexError, json_tree::Field};

pub mod reduce;

pub(super) const NAME: &str = "variable_width_histogram";

/// How many clusters a shard has for each bucket asked for, unless the request says otherwise.
const CLUSTERS: usize = 50;
/// How many numbers it keeps apart for each cluster, and at most.
const APART: usize = 10;
const MOST_APART: usize = 50_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Varied {
    /// The most buckets to show.
    pub buckets: usize,
    /// `shard_size`: the most clusters of a shard.
    clusters: usize,
    /// `initial_buffer`: how many numbers a shard keeps apart at first.
    apart: usize,
}

impl Varied {
    /// How many clusters the first numbers go into: a few less than there may be, to leave room for later ones.
    fn first(&self) -> usize {
        self.clusters.saturating_mul(3) / 4
    }

    /// Refuses numbers that do not go together.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception`.
    pub fn check(&self, called: &str) -> Result<(), IndexError> {
        let (buckets, most) = (self.buckets, super::max_buckets());
        let why = if buckets > most {
            format!("buckets must be less than {most}")
        } else if self.apart < buckets {
            let apart = self.apart;
            format!(
                "initial_buffer must be at least buckets but was [{apart}<{buckets}] for [{called}]"
            )
        } else if self.first() < buckets {
            let first = self.first();
            format!(
                "3/4 of shard_size must be at least buckets but was [{first}<{buckets}] for [{called}]"
            )
        } else {
            return Ok(());
        };
        Err(IndexError::illegal_argument(why))
    }
}

/// The parameters in `fields` of the aggregation `called` so.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown or invalid one.
pub(super) fn parse(called: &str, fields: &[&Field]) -> Result<AggKind, IndexError> {
    let mut buckets = 10;
    let (mut clusters, mut apart) = (None, None);
    for field in fields {
        let count = |least: usize| {
            let refused = |cause| refused(NAME, field, field.value.pos, cause);
            let count = whole(field).ok_or_else(|| mistyped(NAME, field))?;
            let count = usize::try_from(count.map_err(refused)?).ok();
            count.filter(|count| *count > least).ok_or_else(|| {
                refused(IndexError::illegal_argument(format!(
                    "{} must be greater than [{least}] for [{called}]",
                    field.name
                )))
            })
        };
        match field.name.as_str() {
            "buckets" => buckets = count(0)?,
            "shard_size" => clusters = Some(count(1)?),
            "initial_buffer" => apart = Some(count(0)?),
            // It has no effect: the aggregation takes no dates.
            "time_zone" => {
                Zone::of_agg(NAME, field)?;
            }
            _ => return Err(unknown(NAME, field)),
        }
    }
    let clusters = clusters.unwrap_or(buckets.saturating_mul(CLUSTERS));
    Ok(AggKind::Varied(Varied {
        buckets,
        clusters,
        apart: apart.unwrap_or(clusters.saturating_mul(APART).min(MOST_APART)),
    }))
}

/// Refuses a `variable_width_histogram` in `subs`, those of `agg`, when `agg` may have more than one bucket or, as
/// `is_many` says, one around it does.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub(super) fn check_place(aggs: &[Agg], is_many: bool) -> Result<(), IndexError> {
    for agg in aggs {
        if is_many && matches!(agg.kind, AggKind::Varied(_)) {
            return Err(IndexError::illegal_argument(format!(
                "[{NAME}] cannot be nested inside an aggregation that collects more than a single bucket."
            )));
        }
        let has_one = match &agg.kind {
            AggKind::Filters(filters) => {
                filters.filters.len() + usize::from(filters.other.is_some()) == 1
            }
            AggKind::Range { ranges, .. } => ranges.len() == 1,
            AggKind::IpRange(ranges) => ranges.ranges.len() == 1,
            AggKind::GeoDistance(rings) => rings.rings.len() == 1,
            kind => kind.is_single(),
        };
        check_place(&agg.subs, is_many || !has_one)?;
    }
    Ok(())
}

/// Numbers close together.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Cluster {
    min: f64,
    max: f64,
    /// Their average.
    centre: f64,
    pub bucket: Bucket,
}

impl Cluster {
    fn of(value: f64, agg: &Agg) -> Self {
        breaker::grew(size_of::<Self>());
        Self {
            min: value,
            max: value,
            centre: value,
            bucket: Bucket::new(&agg.subs, true),
        }
    }

    /// Takes `value` in, whose document the bucket counts later.
    fn widen(&mut self, value: f64, size: u64) {
        let size = count(size);
        self.min = self.min.min(value);
        self.max = self.max.max(value);
        self.centre = (self.centre * size + value) / (size + 1.0);
    }
}

/// What a shard, or all of them, found.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Clusters {
    /// By their centres once `is_sorted`; until then a cluster for each number, as they came.
    pub(super) all: Vec<Cluster>,
    is_sorted: bool,
    /// The average distance of two centres next to each other.
    #[serde(skip)]
    distance: f64,
    /// Whether they come from other shards, each of which has joined its own.
    #[serde(skip)]
    pub(super) is_reduced: bool,
    /// Whether they are those of one shard, which has joined them already.
    #[serde(skip)]
    is_joined: bool,
}

impl Clusters {
    /// Joins those of a shard now, for what is counted once for each bucket.
    pub(super) fn join(&mut self, agg: &Agg, asked: &Varied) {
        self.all = reduce::shard(agg, asked, std::mem::take(self));
        (self.is_sorted, self.is_joined) = (true, true);
    }

    /// Sorts the numbers kept apart into clusters.
    fn settle(&mut self, agg: &Agg, asked: &Varied) {
        if std::mem::replace(&mut self.is_sorted, true) || self.all.is_empty() {
            return;
        }
        let mut apart = std::mem::take(&mut self.all);
        apart.sort_by(|one, other| one.centre.total_cmp(&other.centre));
        let several = apart.len() > 1;
        let share = apart.len().div_ceil(asked.first().max(1));
        for (place, one) in apart.into_iter().enumerate() {
            match self.all.last_mut() {
                Some(last) if place % share != 0 => {
                    last.widen(one.centre, last.bucket.count);
                    last.bucket.merge(one.bucket, agg);
                }
                _ => self.all.push(one),
            }
        }
        if several {
            self.measure();
        }
    }

    fn measure(&mut self) {
        if let (Some(first), Some(last)) = (self.all.first(), self.all.last()) {
            // Not a number for a single cluster, which then takes every number.
            self.distance = (last.centre - first.centre) / (to_f64_of(self.all.len()) - 1.0);
        }
    }

    /// The cluster that `value` goes into.
    fn place(&mut self, agg: &Agg, asked: &Varied, value: f64) -> usize {
        if !self.is_sorted {
            self.all.push(Cluster::of(value, agg));
            return self.all.len() - 1;
        }
        let nearest = self.nearest(value);
        let centre = self.all[nearest].centre;
        if (centre - value).abs() > 2.0 * self.distance && self.all.len() < asked.clusters {
            let place = nearest + usize::from(value > centre);
            self.all.insert(place, Cluster::of(value, agg));
            self.measure();
            return place;
        }
        let size = self.all[nearest].bucket.count;
        self.all[nearest].widen(value, size);
        if nearest == 0 || nearest + 1 == self.all.len() {
            self.measure();
        }
        nearest
    }

    /// The cluster whose centre is nearest to `value`; of two as near, the one that OpenSearch's search ends at.
    fn nearest(&self, value: f64) -> usize {
        let centre = |place: usize| self.all[place].centre;
        let nearer = |one: usize, other: usize| {
            if (centre(one) - value).abs() < (centre(other) - value).abs() {
                one
            } else {
                other
            }
        };
        let (mut from, mut to) = (0, self.all.len() - 1);
        while from < to {
            let middle = usize::midpoint(from, to);
            if centre(middle) < value {
                if centre(middle + 1) > value {
                    return nearer(middle, middle + 1);
                }
                from = middle + 1;
            } else if centre(middle) > value {
                if middle > from && centre(middle - 1) < value {
                    return nearer(middle, middle - 1);
                }
                if middle == 0 {
                    return 0;
                }
                to = middle - 1;
            } else {
                return middle;
            }
        }
        from
    }

    /// Adds `other`, what another shard found.
    pub(super) fn merge(&mut self, other: Self, agg: &Agg) {
        let AggKind::Varied(asked) = &agg.kind else {
            return;
        };
        let mut more = reduce::shard(agg, asked, other);
        breaker::grew(more.len() * size_of::<Cluster>());
        self.all.append(&mut more);
        (self.is_sorted, self.is_reduced) = (true, true);
        self.is_joined = false;
    }
}

fn count(count: u64) -> f64 {
    to_f64(i64::try_from(count).unwrap_or(i64::MAX))
}

fn to_f64_of(length: usize) -> f64 {
    to_f64(i64::try_from(length).unwrap_or(i64::MAX))
}

/// Adds `docs` to what a shard `found`.
pub(super) fn collect(
    agg: &Agg,
    plan: &Plan,
    reader: &mut Reader,
    found: &mut Clusters,
    docs: &[DocId],
) {
    let AggKind::Varied(asked) = &agg.kind else {
        return;
    };
    for &doc in docs {
        if breaker::tripped() {
            return;
        }
        reader.read_values(plan, doc);
        let mut before = None;
        for place in 0..reader.values.len() {
            let Some(value) = reader.values[place].number() else {
                continue;
            };
            if before.replace(value) == Some(value) {
                continue;
            }
            let place = found.place(agg, asked, value);
            let bucket = &mut found.all[place].bucket;
            bucket.count += 1;
            block::collect(
                &agg.subs,
                &plan.subs,
                &mut reader.subs,
                &mut bucket.subs,
                &[doc],
            );
            if found.all.len() >= asked.apart {
                found.settle(agg, asked);
            }
        }
    }
}

#[cfg(test)]
mod tests;
