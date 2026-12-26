//! The histogram that `percentiles` and `percentile_ranks` count in with `hdr`: buckets of the same relative width, so
//! that every value keeps as many digits as asked.
//! <https://docs.opensearch.org/3.10/aggregations/metric/percentile/#hdr-histogram>
//!
//! It answers as the `DoubleHistogram` of `HdrHistogram` 2.2.2, but keeps only the buckets that hold a value. A bucket is
//! named by the first bits of its values: the exponent, and as much of the fraction as the digits need.
//! <https://github.com/HdrHistogram/HdrHistogram/blob/HdrHistogram-2.2.2/src/main/java/org/HdrHistogram/DoubleHistogram.java>

use std::collections::BTreeMap;

use super::values::count_f64;
use crate::breaker;

/// The digits kept when the request names none.
pub const DIGITS: u8 = 3;

/// The most digits a request may ask for.
pub const MOST_DIGITS: u8 = 5;

/// About how many bytes one more bucket takes.
const BUCKET: usize = 24;

/// The bits of an `f64` after its exponent.
const FRACTION: u32 = f64::MANTISSA_DIGITS - 1;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Hdr {
    /// How many bits of the fraction tell buckets apart.
    bits: u32,
    total: u64,
    counts: BTreeMap<u64, u64>,
}

impl Hdr {
    /// An empty histogram that keeps `digits` digits.
    #[must_use]
    pub fn new(digits: u8) -> Self {
        // The least power of two that tells apart 2 * 10^digits whole numbers, and half of it for each exponent.
        let whole = 2 * 10_u64.pow(u32::from(digits.min(MOST_DIGITS)));
        Self {
            bits: whole.next_power_of_two().ilog2() - 1,
            total: 0,
            counts: BTreeMap::new(),
        }
    }

    /// About how many bytes it keeps.
    #[must_use]
    pub fn kept_bytes(&self) -> usize {
        size_of::<Self>() + self.counts.len() * BUCKET
    }

    /// Counts `value`, which must not be negative.
    pub fn add(&mut self, value: f64) {
        self.count(self.bucket(value), 1);
    }

    /// Counts what `more` counted too.
    pub fn merge(&mut self, more: Self) {
        for (bucket, count) in more.counts {
            self.count(bucket, count);
        }
    }

    fn count(&mut self, bucket: u64, count: u64) {
        self.total += count;
        *self.counts.entry(bucket).or_insert_with(|| {
            breaker::grew(BUCKET);
            0
        }) += count;
    }

    fn bucket(&self, value: f64) -> u64 {
        // `abs` for the sign of -0.0.
        value.abs().to_bits() >> (FRACTION - self.bits)
    }

    /// The least value of `bucket`.
    fn start(&self, bucket: u64) -> f64 {
        f64::from_bits(bucket << (FRACTION - self.bits))
    }

    /// The value that `percent` of the values do not go over; `NaN` without values.
    #[must_use]
    pub fn value(&self, percent: f64) -> f64 {
        let wanted = percent.next_down().clamp(0.0, 100.0) * count_f64(self.total) / 100.0;
        let wanted = wanted.ceil().max(1.0);
        let mut seen = 0;
        let found = self.counts.iter().find(|(_, count)| {
            seen += **count;
            count_f64(seen) >= wanted
        });
        let Some((bucket, _)) = found else {
            return f64::NAN;
        };
        let start = self.start(*bucket);
        if percent == 0.0 || start == 0.0 {
            return start;
        }
        // The last value of the bucket, in steps of the width of the buckets with the least exponent.
        let least = self.counts.keys().find(|bucket| **bucket > 0);
        let step = self.width(*least.unwrap_or(bucket));
        start + (self.width(*bucket) - step)
    }

    /// How far `bucket`, which is not that of zero, reaches.
    fn width(&self, bucket: u64) -> f64 {
        self.start(bucket + 1) - self.start(bucket)
    }

    /// The percent of the values that are in the bucket of `value` or below it; `NaN` without values.
    #[must_use]
    pub fn rank(&self, value: f64) -> f64 {
        if self.total == 0 {
            return f64::NAN;
        }
        if value < 0.0 {
            return 0.0;
        }
        let below: u64 = self
            .counts
            .range(..=self.bucket(value))
            .map(|(_, count)| count)
            .sum();
        100.0 * count_f64(below) / count_f64(self.total)
    }
}

#[cfg(test)]
mod tests;
