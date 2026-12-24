//! Sketches of vectors (ADR 0187): of each number whether it is below 0, in one bit, so that very many can be read and
//! compared fast. A sketch tells about how near its vector is, enough to choose which to compare in full.
//!
//! The product of a query with a vector is close to that with the signs of the vector's numbers, times a factor that each
//! vector has: the square of its length divided by the sum of its numbers without their signs (as in `RaBitQ`).

use num_traits::AsPrimitive;

use super::space::{Probe, Space, square};

/// How many numbers of a query go into one table, by the bits that a byte has.
const EACH: usize = 8;

/// How many words `dimension` numbers take, and the one before them.
#[must_use]
pub fn words(dimension: usize) -> usize {
    1 + dimension.div_ceil(64)
}

/// The sketch of `vector`: the square of its length and its factor in the first word, then a bit for each number, the first
/// in the lowest: 1 below 0.
#[must_use]
pub fn pack(vector: &[f32]) -> Vec<u64> {
    let square = square(vector);
    let sum: f32 = vector.iter().map(|number| number.abs()).sum();
    let factor = if sum > 0.0 { square / sum } else { 0.0 };
    let bits = |numbers: &[f32]| {
        let numbers = numbers.iter().enumerate();
        numbers.fold(0, |bits, (at, number)| {
            bits | u64::from(*number < 0.0) << at
        })
    };
    let first = u64::from(factor.to_bits()) << 32 | u64::from(square.to_bits());
    std::iter::once(first)
        .chain(vector.chunks(64).map(bits))
        .collect()
}

/// A vector to compare sketches with, in a space that products tell: `l2`, `cosinesimil` or `innerproduct`.
pub struct Sketched {
    space: Space,
    /// The square of its length.
    square: f32,
    /// For each eight of its numbers, their sum with the signs that each byte stands for.
    tables: Vec<[f32; 1 << EACH]>,
}

impl Sketched {
    #[must_use]
    pub fn new(probe: &Probe) -> Self {
        let (vector, square) = probe.vector();
        let table = |numbers: &[f32]| {
            std::array::from_fn(|byte| {
                let numbers = numbers.iter().enumerate();
                let signed = numbers.map(|(at, number)| match byte >> at & 1 {
                    0 => *number,
                    _ => -number,
                });
                signed.sum()
            })
        };
        Self {
            space: probe.space(),
            square,
            tables: vector.chunks(EACH).map(table).collect(),
        }
    }

    /// About how far the vector of `sketch` is, as [`Probe::distance`] measures it; in `cosinesimil`, a number in the same
    /// order.
    #[must_use]
    pub fn distance(&self, sketch: &[u64]) -> f32 {
        let Some((first, bits)) = sketch.split_first() else {
            return f32::INFINITY;
        };
        let half = |word: u64| -> f32 { f32::from_bits((word & u64::from(u32::MAX)).as_()) };
        let (square, factor) = (half(*first), half(first >> 32));
        let mut sum = 0.0;
        for (tables, word) in self.tables.chunks(8).zip(bits) {
            for (table, byte) in tables.iter().zip(word.to_le_bytes()) {
                sum += table[usize::from(byte)];
            }
        }
        let product = sum * factor;
        match self.space {
            Space::InnerProduct => -product,
            Space::Cosine => -product / square.sqrt(),
            _ => square + self.square - 2.0 * product,
        }
    }
}

#[cfg(test)]
mod tests;
