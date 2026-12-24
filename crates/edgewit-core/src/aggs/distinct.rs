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
//! bytes of a keyword, `mix64` of a number's bits). OpenSearch corrects its raw estimate with `HyperLogLog++`'s bias
//! tables; Edgewit uses Ertl's improved estimator (<https://arxiv.org/abs/1702.01284>), which needs no tables. Both
//! have a standard error of about `1.04 / sqrt(2^p)`, 0.8% for the default, but their estimates are not identical.

use std::collections::BTreeSet;

use super::values::{Key, to_f64, to_i64};
use crate::breaker;

/// OpenSearch's `precision_threshold` when the request sets none.
pub const DEFAULT_THRESHOLD: u64 = 3000;
const MIN_PRECISION: u32 = 4;
const MAX_PRECISION: u32 = 18;

/// The sketch precision OpenSearch derives from `precision_threshold` (`HyperLogLogPlusPlus.precisionFromThreshold`).
#[must_use]
pub fn precision(threshold: u64) -> u32 {
    // ceil(threshold / 0.75) entries of four bytes each; `bitsRequired(0)` is 1.
    let bytes = threshold.saturating_mul(4).div_ceil(3).saturating_mul(4);
    (u64::BITS - bytes.leading_zeros()).clamp(MIN_PRECISION, MAX_PRECISION)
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
        }
    }

    /// Adds the values `other` saw: another shard's, or another segment's.
    pub fn merge(&mut self, other: Self) {
        match other {
            Self::Exact { keys, .. } => {
                for key in keys {
                    self.insert(key);
                }
            }
            Self::Sketch(other) => match self {
                Self::Exact { keys, precision } => {
                    let mut sketch = Sketch::of(*precision, keys);
                    sketch.merge(&other);
                    *self = Self::Sketch(sketch);
                }
                Self::Sketch(sketch) => sketch.merge(&other),
            },
        }
    }

    /// The number of distinct values: exact up to [`exact_limit`], estimated past it.
    #[must_use]
    pub fn count(&self) -> u64 {
        match self {
            Self::Exact { keys, .. } => u64::try_from(keys.len()).unwrap_or(u64::MAX),
            Self::Sketch(sketch) => sketch.estimate(),
        }
    }
}

/// A `HyperLogLog` sketch: `2^precision` registers, each the highest rank of a hash that fell into it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Sketch {
    precision: u32,
    registers: Vec<u8>,
}

impl Sketch {
    fn of(precision: u32, keys: &BTreeSet<Key>) -> Self {
        breaker::grew(1 << precision);
        let mut sketch = Self {
            precision,
            registers: vec![0; 1 << precision],
        };
        for key in keys {
            sketch.insert(key);
        }
        sketch
    }

    fn insert(&mut self, key: &Key) {
        let hash = hash(key);
        // The top `precision` bits pick the register; the rank is one more than the leading zeros of the rest.
        let index = usize::try_from(hash >> (u64::BITS - self.precision)).unwrap_or(0);
        let rest = hash << self.precision;
        let rank = (rest.leading_zeros() + 1).min(u64::BITS - self.precision + 1);
        let rank = u8::try_from(rank).unwrap_or(u8::MAX);
        let register = &mut self.registers[index];
        *register = (*register).max(rank);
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

/// The 64-bit hash OpenSearch's cardinality uses: murmur3's first half for a keyword's bytes, `mix64` for a number.
fn hash(key: &Key) -> u64 {
    match key {
        Key::Long(n) => mix64(n.cast_unsigned()),
        Key::Big(n) => mix64(*n),
        Key::Double(x) => mix64(x.to_bits()),
        Key::Text(text) => murmur3(text.as_bytes()),
        Key::Nothing => 0,
    }
}

/// `MurmurHash3` x64 128 with seed 0, first 64 bits.
pub(super) fn murmur3(bytes: &[u8]) -> u64 {
    const C1: u64 = 0x87c3_7b91_1142_53d5;
    const C2: u64 = 0x4cf5_ad43_2745_937f;
    let word = |chunk: &[u8]| {
        chunk
            .iter()
            .rev()
            .fold(0_u64, |word, byte| (word << 8) | u64::from(*byte))
    };
    let mix1 = |k: u64| k.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
    let mix2 = |k: u64| k.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
    let (mut h1, mut h2) = (0_u64, 0_u64);
    let mut blocks = bytes.chunks_exact(16);
    for block in &mut blocks {
        h1 ^= mix1(word(&block[..8]));
        h1 = h1
            .rotate_left(27)
            .wrapping_add(h2)
            .wrapping_mul(5)
            .wrapping_add(0x52dc_e729);
        h2 ^= mix2(word(&block[8..]));
        h2 = h2
            .rotate_left(31)
            .wrapping_add(h1)
            .wrapping_mul(5)
            .wrapping_add(0x3849_5ab5);
    }
    let tail = blocks.remainder();
    if tail.len() > 8 {
        h2 ^= mix2(word(&tail[8..]));
    }
    if !tail.is_empty() {
        h1 ^= mix1(word(&tail[..tail.len().min(8)]));
    }
    let length = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    h1 ^= length;
    h2 ^= length;
    h1 = h1.wrapping_add(h2);
    h2 = h2.wrapping_add(h1);
    h1 = mix64(h1);
    h2 = mix64(h2);
    h1.wrapping_add(h2)
}

/// murmur3's finalizer, OpenSearch's `BitMixer.mix64`.
fn mix64(mut k: u64) -> u64 {
    k ^= k >> 33;
    k = k.wrapping_mul(0xff51_afd7_ed55_8ccd);
    k ^= k >> 33;
    k = k.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    k ^ (k >> 33)
}

#[cfg(test)]
mod tests;
