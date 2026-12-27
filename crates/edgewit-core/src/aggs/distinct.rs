//! The distinct values a `cardinality` aggregation counts, as OpenSearch counts them: exactly up to a limit that
//! `precision_threshold` sets (3000 by default), then estimated from a `HyperLogLog` sketch of a fixed size, so memory
//! stops growing with the number of distinct values (ADR 0020).
//! <https://docs.opensearch.org/3.10/aggregations/metric/cardinality/>
//!
//! The precision and the limit follow OpenSearch's `HyperLogLogPlusPlus`. The precision `p` is the bits a hash table
//! of `precision_threshold / 0.75` four-byte entries needs, from 4 to 18 (14 for the default threshold). Counting
//! stays exact while there are at most `2^p / 4 * 0.75` distinct values (3072 for the default). Up to there OpenSearch
//! counts 32-bit hashes of the values and Edgewit counts the values themselves, so Edgewit is exact where OpenSearch
//! is almost exact. Past it both estimate from `2^p` one-byte registers filled with the same hashes (murmur3 of the
//! bytes of a keyword, `mix` of a number's bits). OpenSearch corrects its raw estimate with `HyperLogLog++`'s bias
//! tables; Edgewit uses Ertl's improved estimator (<https://arxiv.org/abs/1702.01284>), which needs no tables. Both
//! have a standard error of about `1.04 / sqrt(2^p)`, 0.8% for the default, but their estimates are not identical.
//!
//! The sketches of an `hll` field ([`crate::sketch`], ADR 0394) keep no values: up to the same limit they hold codes of
//! hashes, which are counted as OpenSearch counts them.

use std::collections::BTreeSet;

use super::values::{Key, to_f64, to_i64};
use crate::{
    breaker,
    error::IndexError,
    murmur::murmur3,
    sketch::{Held, PRECISIONS, Stored, encode, place, place_of},
    stop,
};

/// OpenSearch's `precision_threshold` when the request sets none.
pub const DEFAULT_THRESHOLD: u64 = 3000;

/// What the name of a `cardinality` starts with that is shown as its sketch and not as a number: a rollup job keeps that.
pub const SKETCH: &str = "\u{0}sketch of ";

/// The sketch precision OpenSearch derives from `precision_threshold` (`HyperLogLogPlusPlus.precisionFromThreshold`).
#[must_use]
pub fn precision(threshold: u64) -> u32 {
    // ceil(threshold / 0.75) entries of four bytes each; `bitsRequired(0)` is 1.
    let bytes = threshold.saturating_mul(4).div_ceil(3).saturating_mul(4);
    (u64::BITS - bytes.leading_zeros()).clamp(*PRECISIONS.start(), *PRECISIONS.end())
}

/// How many distinct values are counted exactly at `precision`: OpenSearch's linear-counting limit.
#[must_use]
pub fn exact_limit(precision: u32) -> usize {
    (1 << precision) / 4 * 3 / 4
}

/// The distinct values seen so far.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum Distinct {
    /// Every value, while there are at most [`exact_limit`] of them.
    Exact {
        keys: BTreeSet<Key>,
        precision: u32,
    },
    Sketch(Sketch),
    /// The codes of the hashes that stored sketches hold, while there are at most [`exact_limit`] of them.
    Codes {
        codes: BTreeSet<u32>,
        precision: u32,
    },
}

impl Distinct {
    #[must_use]
    pub fn new(precision: u32) -> Self {
        Self::Exact {
            keys: BTreeSet::new(),
            precision,
        }
    }

    pub fn insert(&mut self, key: Key) {
        match self {
            Self::Exact { keys, precision } => {
                let bytes = breaker::ENTRY
                    + match &key {
                        Key::Text(text) => text.len(),
                        _ => 0,
                    };
                if keys.insert(key) {
                    breaker::grew(bytes);
                }
                if keys.len() > exact_limit(*precision) {
                    *self = Self::Sketch(Sketch::of(*precision, keys));
                }
            }
            Self::Sketch(sketch) => sketch.insert(&key),
            Self::Codes { precision, .. } => {
                let code = encode(hash(&key), *precision);
                self.insert_codes([code]);
            }
        }
    }

    /// Adds the hashes of a sketch that a document holds.
    pub fn add(&mut self, stored: Stored) {
        let precision = stored.precision;
        self.merge(match stored.held {
            Held::Codes(codes) => {
                let mut held = Self::Codes {
                    codes: BTreeSet::new(),
                    precision,
                };
                held.insert_codes(codes);
                held
            }
            Held::Registers(registers) => {
                breaker::grew(registers.len());
                Self::Sketch(Sketch {
                    precision,
                    registers,
                })
            }
        });
    }

    /// Adds the values `other` saw: another shard's, or another segment's. Ends the search when both saw some and have not
    /// the same precision, as OpenSearch does.
    pub fn merge(&mut self, other: Self) {
        if other.is_empty() {
            return;
        }
        if self.is_empty() {
            *self = other;
            return;
        }
        if self.precision() != other.precision() {
            let why = format!(
                "Cannot merge HLL++ sketches with different precision: {} vs {}",
                self.precision(),
                other.precision()
            );
            // The segments of a shard share a mapping: only the answers of several can differ.
            stop::fail(IndexError::illegal_argument(why).in_reduce());
            return;
        }
        match other {
            Self::Exact { keys, .. } => {
                for key in keys {
                    self.insert(key);
                }
            }
            Self::Sketch(other) => {
                self.as_registers().merge(&other);
            }
            Self::Codes { codes, .. } => self.insert_codes(codes),
        }
    }

    /// Adds `more` codes, made for this precision.
    fn insert_codes(&mut self, more: impl IntoIterator<Item = u32>) {
        if let Self::Exact { keys, precision } = self {
            *self = Self::Codes {
                codes: codes_of(keys, *precision),
                precision: *precision,
            };
        }
        for code in more {
            match self {
                Self::Codes { codes, precision } => {
                    if codes.insert(code) {
                        breaker::grew(breaker::ENTRY);
                    }
                    if codes.len() > exact_limit(*precision) {
                        self.as_registers();
                    }
                }
                Self::Sketch(sketch) => sketch.raise(place_of(code, sketch.precision)),
                Self::Exact { .. } => {}
            }
        }
    }

    /// Goes on as registers.
    fn as_registers(&mut self) -> &mut Sketch {
        let sketch = match self {
            Self::Sketch(sketch) => return sketch,
            Self::Exact { keys, precision } => Sketch::of(*precision, keys),
            Self::Codes { codes, precision } => {
                let mut sketch = Sketch::new(*precision);
                for code in codes.iter() {
                    sketch.raise(place_of(*code, *precision));
                }
                sketch
            }
        };
        *self = Self::Sketch(sketch);
        self.as_registers()
    }

    fn precision(&self) -> u32 {
        match self {
            Self::Exact { precision, .. } | Self::Codes { precision, .. } => *precision,
            Self::Sketch(sketch) => sketch.precision,
        }
    }

    /// Whether it saw nothing.
    fn is_empty(&self) -> bool {
        match self {
            Self::Exact { keys, .. } => keys.is_empty(),
            Self::Codes { codes, .. } => codes.is_empty(),
            Self::Sketch(_) => false,
        }
    }

    /// The number of distinct values: exact up to [`exact_limit`], estimated past it.
    #[must_use]
    pub fn count(&self) -> u64 {
        match self {
            Self::Exact { keys, .. } => u64::try_from(keys.len()).unwrap_or(u64::MAX),
            Self::Codes { codes, .. } => counted(codes.len()),
            Self::Sketch(sketch) => sketch.estimate(),
        }
    }

    /// As a document of an `hll` field holds it; none when it saw nothing.
    #[must_use]
    pub fn text(&self) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let stored = Stored {
            precision: self.precision(),
            held: match self {
                Self::Exact { keys, precision } => Held::Codes(codes_of(keys, *precision)),
                Self::Codes { codes, .. } => Held::Codes(codes.clone()),
                Self::Sketch(sketch) => Held::Registers(sketch.registers.clone()),
            },
        };
        Some(stored.text())
    }
}

fn codes_of(keys: &BTreeSet<Key>, precision: u32) -> BTreeSet<u32> {
    let codes = keys.iter().map(|key| encode(hash(key), precision));
    codes.collect()
}

/// How many hashes most likely have `codes` different codes, of which there are 2^25 (linear counting).
fn counted(codes: usize) -> u64 {
    let all = f64::from(1 << 25);
    let seen = to_f64(i64::try_from(codes).unwrap_or(i64::MAX));
    let count = all * (all / (all - seen)).ln();
    u64::try_from(to_i64(count.round())).unwrap_or(0)
}

/// A `HyperLogLog` sketch: `2^precision` registers, each the highest rank of a hash that fell into it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Sketch {
    precision: u32,
    registers: Vec<u8>,
}

impl Sketch {
    fn new(precision: u32) -> Self {
        breaker::grew(1 << precision);
        Self {
            precision,
            registers: vec![0; 1 << precision],
        }
    }

    fn of(precision: u32, keys: &BTreeSet<Key>) -> Self {
        let mut sketch = Self::new(precision);
        for key in keys {
            sketch.insert(key);
        }
        sketch
    }

    fn insert(&mut self, key: &Key) {
        self.raise(place(hash(key), self.precision));
    }

    /// Keeps `rank` in `register` when it is higher than the one there.
    fn raise(&mut self, (register, rank): (usize, u8)) {
        if let Some(kept) = self.registers.get_mut(register) {
            *kept = (*kept).max(rank);
        }
    }

    fn merge(&mut self, other: &Self) {
        for (register, more) in self.registers.iter_mut().zip(&other.registers) {
            *register = (*register).max(*more);
        }
    }

    /// Ertl's improved estimator: the registers' rank histogram through `sigma` and `tau`.
    fn estimate(&self) -> u64 {
        let q = usize::try_from(u64::BITS - self.precision).unwrap_or(0);
        let mut ranks = vec![0_i64; q + 2];
        for register in &self.registers {
            ranks[usize::from(*register)] += 1;
        }
        let m = to_f64(1 << self.precision);
        let mut z = m * tau(1.0 - to_f64(ranks[q + 1]) / m);
        for k in (1..=q).rev() {
            z = 0.5 * (z + to_f64(ranks[k]));
        }
        z += m * sigma(to_f64(ranks[0]) / m);
        let estimate = m * m / (2.0 * std::f64::consts::LN_2) / z;
        u64::try_from(to_i64(estimate.round())).unwrap_or(0)
    }
}

fn sigma(x: f64) -> f64 {
    if x >= 1.0 {
        return f64::INFINITY;
    }
    let (mut x, mut y, mut z) = (x, 1.0, x);
    loop {
        x *= x;
        let previous = z;
        z += x * y;
        y += y;
        if z.to_bits() == previous.to_bits() {
            return z;
        }
    }
}

fn tau(x: f64) -> f64 {
    if x <= 0.0 || x >= 1.0 {
        return 0.0;
    }
    let (mut x, mut y, mut z) = (x, 1.0, 1.0 - x);
    loop {
        x = x.sqrt();
        let previous = z;
        y *= 0.5;
        z -= (1.0 - x).powi(2) * y;
        if z.to_bits() == previous.to_bits() {
            return z / 3.0;
        }
    }
}

/// The 64-bit hash OpenSearch's cardinality uses: murmur3's first half for a keyword's bytes, `mix` for a number.
fn hash(key: &Key) -> u64 {
    match key {
        Key::Long(n) => mix(n.cast_unsigned()),
        Key::Big(n) => mix(*n),
        Key::Double(x) => mix(x.to_bits()),
        Key::Text(text) => murmur3(text.as_bytes()).0,
        Key::Nothing => 0,
    }
}

/// OpenSearch's `BitMixer.mix64`.
fn mix(mut bits: u64) -> u64 {
    bits = (bits ^ bits >> 32).wrapping_mul(0x4cd6_944c_5cc2_0b6d);
    bits = (bits ^ bits >> 29).wrapping_mul(0xfc12_c5b1_9d32_59e9);
    bits ^ bits >> 32
}

#[cfg(test)]
mod tests;
