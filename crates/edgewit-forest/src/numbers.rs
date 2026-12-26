//! Small arithmetic that several modules need.

use num_traits::AsPrimitive;

/// Whether both are the same number in every place. Points hold no `-0`.
pub fn is_same(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits())
}

/// Moves the `values` to the left and puts `next` behind them.
pub fn shift_in<T: Copy>(values: &mut [T], next: &[T]) {
    values.copy_within(next.len().., 0);
    let start = values.len() - next.len();
    values[start..].copy_from_slice(next);
}

pub fn count(count: usize) -> f64 {
    count.as_()
}

/// `value` as a float that is not `-0`.
pub fn narrow(value: f64) -> f32 {
    if value == 0.0 { 0.0 } else { value.as_() }
}

/// `a` where it is more than `b`, as Java's `max` with a number that is not `NaN`.
pub fn above(a: f32, b: f32) -> f64 {
    f64::from((a - b).max(0.0))
}
