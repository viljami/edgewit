//! Areas whose sides cross, which cannot always be told by the size of their triangles.

use num_traits::AsPrimitive;

use crate::geo::shape::{area::Edges, rings::edges};

/// Whether two sides of `rings` cross, each with its ends more than two steps to either side of the other: rounded to the
/// steps, a corner that lies on a side may be just over it.
pub(super) fn is_in(rings: &[Vec<[i64; 2]>]) -> bool {
    let sides = || rings.iter().flat_map(|ring| edges(ring));
    let place = |spot: [i64; 2]| -> [f64; 2] { spot.map(AsPrimitive::as_) };
    let all = Edges::of(sides().map(|(from, to)| (place(from), place(to))).collect());
    sides().any(|(from, to)| all.are_crossed((place(from), place(to)), 2.0))
}
