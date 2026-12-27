//! What a tree says of a point, on the way down to where the point would be and up again.

pub mod blame;
pub mod fill;
pub mod score;

use crate::numbers::count;

/// The score of a point that a cut `depth` below the root parts from all others: the deeper, the more usual it is.
fn unseen(depth: usize) -> f64 {
    1.0 / (count(depth) + 1.0)
}

/// The score of a point that the tree has `times` times.
fn seen(depth: usize, times: u32) -> f64 {
    1.0 / (count(depth) + (f64::from(times) + 1.0).ln() / 2_f64.ln())
}

/// How much less a point says that `times` of the `all` points of the tree are.
fn damp(times: u32, all: u32) -> f64 {
    1.0 - f64::from(times) / (2.0 * f64::from(all))
}

/// `score` with as much weight whatever the number of points in the tree.
fn normal(score: f64, all: u32) -> f64 {
    score * (f64::from(all) + 1.0).ln() / 2_f64.ln()
}
