//! Shapes on a flat map (ADR 0298): the coordinates of `xy_point` and `xy_shape` fields are plain numbers with the digits
//! of a `float`, as in Lucene's `XYShape`. Nothing goes around, and any two places can be a side apart.

pub mod point;

use super::pieces::Spot;
use crate::{error::IndexError, search::describe::java_float};

/// `place` as an index has it.
///
/// # Errors
///
/// Lucene's for a coordinate that no `float` holds.
pub(super) fn rounded(place: [f64; 2]) -> Result<[f32; 2], IndexError> {
    let [x, y] = place.map(float);
    match [x, y].into_iter().find(|number| !number.is_finite()) {
        Some(number) => Err(IndexError::illegal_argument(format!(
            "invalid value {}; must be between -3.4028234663852886E38 and 3.4028234663852886E38",
            java_float(number)
        ))),
        None => Ok([x, y]),
    }
}

/// `number` with the digits of a `float`; -0 is 0.
pub(super) fn float(number: f64) -> f32 {
    num_traits::AsPrimitive::<f32>::as_(number) + 0.0
}

/// The place as two whole numbers that go up as its coordinates do.
pub(super) fn spot(place: [f32; 2]) -> Spot {
    place.map(|number| swapped(number.to_bits().cast_signed()))
}

/// The place that [`spot`] made `spot` of.
#[must_use]
pub fn place(spot: Spot) -> [f64; 2] {
    spot.map(|number| f32::from_bits(swapped(number).cast_unsigned()).into())
}

/// The bits of a negative number are in the order of its size.
const fn swapped(bits: i32) -> i32 {
    bits ^ ((bits >> 31) & i32::MAX)
}

#[cfg(test)]
mod tests;
