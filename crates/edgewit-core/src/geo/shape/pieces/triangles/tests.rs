//! The steps before and after an area is cut into triangles.

use rstest::rstest;

use super::{Area, bent, share, stepped};
use crate::geo::shape::rings::Spot;

#[rstest]
#[case::on_the_way(&[[1.0, 1.0], [3.0, 2.0], [5.0, 3.0], [5.0, 9.0]], &[[1.0, 1.0], [5.0, 3.0], [5.0, 9.0]])]
#[case::spike(&[[1.0, 1.0], [5.0, 3.0], [9.0, 5.0], [5.0, 3.0], [2.0, 9.0]], &[[1.0, 1.0], [5.0, 3.0], [2.0, 9.0]])]
#[case::bends(&[[1.0, 1.0], [3.0, 2.5], [5.0, 3.0], [5.0, 9.0]], &[[1.0, 1.0], [3.0, 2.5], [5.0, 3.0], [5.0, 9.0]])]
#[case::line(&[[1.0, 1.0], [3.0, 2.0], [5.0, 3.0]], &[[1.0, 1.0], [3.0, 2.0], [5.0, 3.0]])]
fn places_where_a_ring_does_not_bend_are_left_out(
    #[case] ring: &[Spot],
    #[case] expected: &[Spot],
) {
    assert_eq!(bent(ring), expected);
}

#[rstest]
#[case::apart(&[[0.0, 0.0], [90.0, 0.0], [90.0, 45.0]], 3)]
#[case::last_as_the_first(&[[0.0, 0.0], [90.0, 0.0], [1e-9, 1e-9]], 2)]
#[case::two_alike(&[[0.0, 0.0], [1e-9, 1e-9], [90.0, 0.0]], 2)]
#[case::one(&[[0.0, 0.0], [1e-9, 1e-9]], 1)]
fn places_of_one_step_are_one(#[case] ring: &[Spot], #[case] count: usize) {
    assert_eq!(stepped(ring).len(), count);
}

#[rstest]
#[case::on_it([25, 30], Some(0.5))]
#[case::a_step_beside_it([26, 29], Some(0.5056))]
#[case::beside_it([27, 27], None)]
#[case::its_start([10, 10], None)]
#[case::its_end([40, 50], None)]
#[case::before_it([7, 6], None)]
#[case::past_it([43, 54], None)]
fn a_corner_on_a_side_is_told_by_its_place_there(
    #[case] spot: [i64; 2],
    #[case] expected: Option<f64>,
) {
    let found = share([10, 10], [40, 50], spot);
    assert_eq!(found.is_some(), expected.is_some(), "{found:?}");
    if let (Some(found), Some(expected)) = (found, expected) {
        assert!((found - expected).abs() < 0.03, "{found}");
    }
}

/// Whether triangles count as all of a square with sides of `side` steps when a part of `missing` is not in them.
fn is_enough(side: i64, missing: f64) -> bool {
    let square = vec![[0, 0], [side, 0], [side, side], [0, side]];
    let cut: i64 =
        num_traits::cast(num_traits::cast::<_, f64>(side).unwrap() * (1.0 - missing)).unwrap();
    let mut all = Area::of(std::slice::from_ref(&square));
    all.spots.push([0, cut]);
    all.is_covered(&[square], &[[0, 1, 2], [0, 2, 4]])
}

#[rstest]
#[case::all_of_a_large_one(1_000_000, 0.0, true)]
#[case::nearly_all(1_000_000, 0.000_19, true)]
#[case::too_little(1_000_000, 0.000_3, false)]
#[case::rounding_of_a_small_one(1000, 0.06, true)]
#[case::half_of_a_small_one(1000, 0.2, false)]
#[case::all_of_a_tiny_one(100, 0.0, true)]
fn triangles_must_have_the_size_of_the_area(
    #[case] side: i64,
    #[case] missing: f64,
    #[case] expected: bool,
) {
    assert_eq!(is_enough(side, missing), expected);
}

#[test]
fn a_tiny_area_needs_some_triangle() {
    let square = vec![[0, 0], [100, 0], [100, 100], [0, 100]];
    assert!(!Area::of(std::slice::from_ref(&square)).is_covered(&[square], &[]));
}

#[rstest]
#[case::next_to_each_other(&[[0, 0], [10, 0], [20, 0], [20, 20]], (0, 1), true)]
#[case::last_and_first(&[[0, 0], [10, 0], [20, 0], [20, 20]], (0, 3), true)]
#[case::one_on_the_way(&[[0, 0], [10, 0], [20, 0], [20, 20]], (0, 2), true)]
#[case::the_other_way(&[[0, 0], [10, 0], [20, 0], [20, 20]], (2, 0), true)]
#[case::through_the_area(&[[0, 0], [10, 0], [20, 0], [20, 20]], (1, 3), false)]
#[case::spike_east(&[[0, 0], [30, 0], [20, 0], [20, 20]], (0, 2), false)]
#[case::spike_north(&[[0, 0], [0, 30], [0, 20], [20, 20]], (0, 2), false)]
fn a_side_runs_along_the_ring(
    #[case] ring: &[[i64; 2]],
    #[case] ends: (usize, usize),
    #[case] expected: bool,
) {
    assert_eq!(
        Area::of(&[ring.to_vec()]).has_edge(ends.0, ends.1),
        expected
    );
}
