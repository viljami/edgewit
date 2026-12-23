//! `auto_date_histogram`: buckets of times, no more than asked for, each as long as that takes. A shard starts with a
//! bucket for each second and moves on to longer ones as it finds more ([`State::Auto`](super::state::State)); reducing
//! the shards does the rest ([`reduce`]).
//! <https://docs.opensearch.org/3.10/aggregations/bucket/auto-interval-date-histogram/>

use tantivy::DocId;

use super::{
    block,
    body::{mistyped, refused, unknown},
    calendar::{self, DAY, HOUR, MINUTE},
    grid::whole,
    keyed::Keyed,
    plan::Plan,
    reader::Reader,
    request::{Agg, AggKind, Calendar, Interval},
    state::Bucket,
    values::Key,
    zone::Zone,
};
use crate::{breaker, error::IndexError, json_tree::Field};

pub mod reduce;

pub(super) const NAME: &str = "auto_date_histogram";

/// One of the lengths that buckets may have: a unit, and how many of them.
#[derive(Debug)]
pub(super) struct Length {
    unit: Interval,
    /// About how long the unit is, in milliseconds.
    millis: i64,
    /// Its name in `minimum_interval`.
    name: &'static str,
    /// And in the answer.
    letter: &'static str,
    /// How many of the unit a bucket may span.
    spans: &'static [usize],
}

const LENGTHS: [Length; 6] = [
    Length {
        unit: Interval::Fixed(1000),
        millis: 1000,
        name: "second",
        letter: "s",
        spans: &[1, 5, 10, 30],
    },
    Length {
        unit: Interval::Calendar(Calendar::Minute),
        millis: MINUTE,
        name: "minute",
        letter: "m",
        spans: &[1, 5, 10, 30],
    },
    Length {
        unit: Interval::Calendar(Calendar::Hour),
        millis: HOUR,
        name: "hour",
        letter: "h",
        spans: &[1, 3, 12],
    },
    Length {
        unit: Interval::Calendar(Calendar::Day),
        millis: DAY,
        name: "day",
        letter: "d",
        spans: &[1, 7],
    },
    Length {
        unit: Interval::Calendar(Calendar::Month),
        millis: 30 * DAY,
        name: "month",
        letter: "M",
        spans: &[1, 3],
    },
    Length {
        unit: Interval::Calendar(Calendar::Year),
        millis: 365 * DAY,
        name: "year",
        letter: "y",
        spans: &[1, 5, 10, 20, 50, 100],
    },
];

impl Length {
    /// The most of the unit that a bucket may span.
    fn longest(&self) -> usize {
        self.spans.last().copied().unwrap_or(1)
    }

    /// Whether `count` buckets of the unit are too many to end up as `wanted` ones.
    fn exceeds(&self, count: usize, wanted: usize) -> bool {
        count > wanted * self.longest()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AutoDates {
    /// The most buckets to show.
    pub buckets: usize,
    /// `minimum_interval`, as its place in [`LENGTHS`].
    least: usize,
    pub zone: Zone,
}

impl AutoDates {
    fn length(at: usize) -> &'static Length {
        &LENGTHS[at.min(LENGTHS.len() - 1)]
    }

    /// Whether there is no longer unit than the one at place `at`.
    fn is_longest(at: usize) -> bool {
        at + 1 >= LENGTHS.len()
    }

    /// The start of the bucket that `millis` is in.
    fn round(&self, at: usize, millis: i64) -> i64 {
        calendar::round_in(Self::length(at).unit, &self.zone, millis)
    }

    /// The start of the bucket after the one that starts at `key`.
    fn next(&self, at: usize, key: i64) -> i64 {
        calendar::next_in(Self::length(at).unit, &self.zone, key)
    }

    /// Where a bucket of the length `interval`, such as `30m`, ends that starts at `key`.
    #[must_use]
    pub fn end(&self, key: i64, interval: &str) -> Option<i64> {
        let (count, letter) = interval.split_at_checked(interval.len().checked_sub(1)?)?;
        let at = LENGTHS.iter().position(|length| length.letter == letter)?;
        let count: usize = count.parse().ok()?;
        Some((0..count).fold(key, |key, _| self.next(at, key)))
    }

    /// Refuses more buckets than [`super::max_buckets`] leaves room for while they are still short.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception`.
    pub fn check(&self) -> Result<(), IndexError> {
        let lengths = &LENGTHS[self.least..LENGTHS.len() - 1];
        let longest = lengths.iter().map(Length::longest).max().unwrap_or(1);
        let most = super::max_buckets() / longest;
        if self.buckets > most {
            return Err(IndexError::illegal_argument(format!(
                "buckets must be less than {most}"
            )));
        }
        Ok(())
    }
}

/// The parameters in `fields` of the aggregation `called` so.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown or invalid one.
pub(super) fn parse(called: &str, fields: &[&Field]) -> Result<AggKind, IndexError> {
    let mut asked = AutoDates {
        buckets: 10,
        least: 0,
        zone: Zone::UTC,
    };
    for field in fields {
        let refused = |cause| refused(NAME, field, field.value.pos, cause);
        match field.name.as_str() {
            "buckets" => {
                let count = whole(field).ok_or_else(|| mistyped(NAME, field))?;
                let count = count.map_err(refused)?;
                let count = usize::try_from(count).ok().filter(|count| *count > 0);
                asked.buckets = count.ok_or_else(|| {
                    refused(IndexError::illegal_argument(format!(
                        "buckets must be greater than 0 for [{called}]"
                    )))
                })?;
            }
            "minimum_interval" if field.value.to_value().is_null() => {}
            "minimum_interval" => {
                let name = field.value.to_value();
                let name = name.as_str().ok_or_else(|| mistyped(NAME, field))?;
                let place = LENGTHS.iter().position(|length| length.name == name);
                asked.least = place.ok_or_else(|| {
                    let names: Vec<&str> = LENGTHS.iter().map(|length| length.name).collect();
                    refused(IndexError::illegal_argument(format!(
                        "minimum_interval must be one of [[{}]]",
                        names.join(", ")
                    )))
                })?;
            }
            "time_zone" => {
                asked.zone = Zone::of_agg(NAME, field)?;
            }
            _ => return Err(unknown(NAME, field)),
        }
    }
    Ok(AggKind::AutoDates(asked))
}

/// What a shard, or all of them, found: the buckets by their start, all of one unit.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Found {
    /// The place of the unit in [`LENGTHS`].
    at: usize,
    pub(super) buckets: Keyed,
    /// The first and last start that a bucket was made for, whatever its unit then was.
    #[serde(skip)]
    seen: Option<(i64, i64)>,
}

impl Found {
    #[must_use]
    pub fn new(asked: &AutoDates) -> Self {
        Self {
            at: asked.least,
            buckets: Keyed::default(),
            seen: None,
        }
    }

    /// Notes that a bucket at `key` is new, one of `count`, and says whether they are too many or too far apart for
    /// their unit.
    fn is_past(&mut self, asked: &AutoDates, key: i64, count: usize) -> bool {
        if AutoDates::is_longest(self.at) {
            return false;
        }
        let (first, last) = self.seen.unwrap_or((key, key));
        let (first, last) = (first.min(key), last.max(key));
        self.seen = Some((first, last));
        self.is_over(asked, count)
    }

    fn is_over(&self, asked: &AutoDates, count: usize) -> bool {
        let length = AutoDates::length(self.at);
        let wanted = to_i64(asked.buckets * length.longest());
        let most = wanted.saturating_mul(length.millis);
        let apart = |(first, last): (i64, i64)| last.saturating_sub(first) > most;
        length.exceeds(count, asked.buckets) || self.seen.is_some_and(apart)
    }

    /// Goes on with the unit at place `at`.
    fn move_to(&mut self, agg: &Agg, asked: &AutoDates, at: usize) {
        self.at = at;
        for (key, bucket) in std::mem::take(&mut self.buckets).into_sorted() {
            if breaker::tripped() {
                return;
            }
            let key = asked.round(at, start(&key));
            let same = self
                .buckets
                .bucket(Key::Long(key), || Bucket::new(&agg.subs, false));
            same.merge(bucket, agg);
        }
    }

    /// Adds `other`, what another shard found.
    pub(super) fn merge(&mut self, other: Self, agg: &Agg) {
        let AggKind::AutoDates(asked) = &agg.kind else {
            return;
        };
        if other.at > self.at {
            self.move_to(agg, asked, other.at);
        }
        for (key, bucket) in other.buckets.into_sorted() {
            if breaker::tripped() {
                return;
            }
            let key = asked.round(self.at, start(&key));
            let same = self
                .buckets
                .bucket(Key::Long(key), || Bucket::new(&agg.subs, false));
            same.merge(bucket, agg);
        }
    }
}

/// The time that the bucket keyed `key` starts at.
fn start(key: &Key) -> i64 {
    match key {
        Key::Long(start) => *start,
        _ => 0,
    }
}

fn to_i64(count: usize) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

/// Adds `docs` to what a shard `found`.
pub(super) fn collect(
    agg: &Agg,
    plan: &Plan,
    reader: &mut Reader,
    found: &mut Found,
    docs: &[DocId],
) {
    let AggKind::AutoDates(asked) = &agg.kind else {
        return;
    };
    // The documents of each bucket; one twice when two of its times are in the bucket by the time it is as long.
    let mut groups: std::collections::BTreeMap<i64, Vec<DocId>> = std::collections::BTreeMap::new();
    for &doc in docs {
        reader.read_values(plan, doc);
        let mut before = None;
        for place in 0..reader.values.len() {
            let Some(millis) = reader.values[place].millis() else {
                continue;
            };
            let key = asked.round(found.at, millis);
            if before.replace(key) == Some(key) {
                continue;
            }
            let is_new = !groups.contains_key(&key);
            groups.entry(key).or_default().push(doc);
            if !is_new || found.buckets.get(&Key::Long(key)).is_some() {
                continue;
            }
            found
                .buckets
                .bucket(Key::Long(key), || Bucket::new(&agg.subs, true));
            let mut is_past = found.is_past(asked, key, found.buckets.len());
            while is_past {
                let at = found.at + 1;
                found.move_to(agg, asked, at);
                for (key, docs) in std::mem::take(&mut groups) {
                    groups.entry(asked.round(at, key)).or_default().extend(docs);
                }
                is_past = !AutoDates::is_longest(at) && found.is_over(asked, found.buckets.len());
            }
        }
    }
    for (key, mut docs) in groups {
        docs.sort_unstable();
        let bucket = found
            .buckets
            .bucket(Key::Long(key), || Bucket::new(&agg.subs, true));
        while !docs.is_empty() {
            let (mut once, mut again) = (Vec::with_capacity(docs.len()), Vec::new());
            for doc in docs {
                let list = if once.last() == Some(&doc) {
                    &mut again
                } else {
                    &mut once
                };
                list.push(doc);
            }
            bucket.count += u64::try_from(once.len()).unwrap_or(u64::MAX);
            block::collect(
                &agg.subs,
                &plan.subs,
                &mut reader.subs,
                &mut bucket.subs,
                &once,
            );
            docs = again;
        }
    }
}

#[cfg(test)]
mod tests;
