//! The curves that a model bends its numbers with, written so that the compiler does several at once.

use ndarray::{Array2, ArrayViewMut1};

use crate::weights::Activation;

/// `n` as a fraction. The sizes in a model are far below the most, 65,535.
#[must_use]
pub fn fraction(n: usize) -> f32 {
    f32::from(u16::try_from(n).unwrap_or(u16::MAX))
}

/// `e` to the power of `x`, within a ten-millionth of it. By Cephes' `expf`.
#[inline]
#[must_use]
pub fn exp(x: f32) -> f32 {
    /// Adding it leaves the whole part of a small number in the lowest bits.
    const SHIFT: f32 = 12_582_912.0;
    const STEPS: [f32; 6] = [
        1.987_569_1e-4,
        1.398_199_9e-3,
        8.333_452e-3,
        4.166_579_6e-2,
        0.166_666_65,
        0.5,
    ];
    let x = x.clamp(-87.0, 88.0);
    let shifted = x * std::f32::consts::LOG2_E + SHIFT;
    let whole = shifted - SHIFT;
    let rest = x - whole * 0.693_359_4 + whole * 2.121_944_4e-4;
    let curve = STEPS.iter().fold(0.0, |sum, step| sum * rest + step);
    let curve = curve * rest * rest + rest + 1.0;
    curve * f32::from_bits(shifted.to_bits().wrapping_add(127) << 23)
}

/// The Gaussian error function, by formula 7.1.26 of Abramowitz and Stegun.
#[inline]
fn erf(x: f32) -> f32 {
    const STEPS: [f32; 5] = [
        1.061_405_4,
        -1.453_152_1,
        1.421_413_8,
        -0.284_496_72,
        0.254_829_6,
    ];
    let size = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * size);
    let curve = STEPS.iter().fold(0.0, |sum, step| (sum + step) * t);
    (1.0 - curve * exp(-size * size)).copysign(x)
}

#[inline]
fn tanh(x: f32) -> f32 {
    1.0 - 2.0 / (exp(2.0 * x) + 1.0)
}

/// Bends each of `numbers`.
pub fn bend(numbers: &mut Array2<f32>, activation: Activation) {
    match activation {
        Activation::Gelu => {
            numbers.mapv_inplace(|x| 0.5 * x * (1.0 + erf(x * std::f32::consts::FRAC_1_SQRT_2)));
        }
        Activation::GeluTanh => numbers.mapv_inplace(|x| {
            let inner = (2.0 * std::f32::consts::FRAC_1_PI).sqrt() * (x + 0.044_715 * x * x * x);
            0.5 * x * (1.0 + tanh(inner))
        }),
        Activation::Relu => numbers.mapv_inplace(|x| x.max(0.0)),
    }
}

/// Makes `row` shares of one: the larger a number, the larger its share.
pub fn softmax(mut row: ArrayViewMut1<f32>) {
    let most = row.fold(f32::NEG_INFINITY, |most, x| most.max(*x));
    row.mapv_inplace(|x| exp(x - most));
    let sum = row.sum();
    row.mapv_inplace(|x| x / sum);
}

/// Makes `row` as long as one.
pub fn normalize(mut row: ArrayViewMut1<f32>) {
    let length = row.dot(&row).sqrt().max(1e-12);
    row.mapv_inplace(|x| x / length);
}

#[cfg(test)]
mod tests;
