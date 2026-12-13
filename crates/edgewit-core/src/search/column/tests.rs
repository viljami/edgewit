use std::{cmp::Ordering, ops::Bound};

use rstest::rstest;

use super::*;

#[rstest]
#[case::integers(Num::Int(2), Num::Int(10), Ordering::Less)]
#[case::mixed(Num::Int(3), Num::Float(2.5), Ordering::Greater)]
#[case::equal_mixed(Num::Int(2), Num::Float(2.0), Ordering::Equal)]
fn numbers_compare_across_kinds(#[case] a: Num, #[case] b: Num, #[case] expected: Ordering) {
    assert_eq!(a.compare(b), expected);
}

#[rstest]
#[case::inside(Num::Int(5), true)]
#[case::on_inclusive_lower(Num::Int(1), true)]
#[case::on_exclusive_upper(Num::Int(9), false)]
#[case::below(Num::Float(0.5), false)]
fn within_respects_bound_kinds(#[case] n: Num, #[case] expected: bool) {
    let lower = Bound::Included(Num::Int(1));
    let upper = Bound::Excluded(Num::Int(9));
    assert_eq!(within(n, &lower, &upper), expected);
}

#[rstest]
#[case::inclusive(Bound::Included(Num::Int(2)), Bound::Included(Num::Int(5)), Some(2..=5))]
#[case::exclusive(Bound::Excluded(Num::Int(2)), Bound::Excluded(Num::Int(5)), Some(3..=4))]
#[case::open(Bound::Unbounded, Bound::Unbounded, Some(i64::MIN..=i64::MAX))]
#[case::float_bound(Bound::Included(Num::Float(1.5)), Bound::Unbounded, None)]
fn int_ranges_hold_the_integers_within_the_bounds(
    #[case] lower: Bound<Num>,
    #[case] upper: Bound<Num>,
    #[case] expected: Option<RangeInclusive<i64>>,
) {
    assert_eq!(int_range(&lower, &upper), expected);
}

#[rstest]
#[case::between_neighbours(Bound::Excluded(Num::Int(2)), Bound::Excluded(Num::Int(3)))]
#[case::past_the_top(Bound::Excluded(Num::Int(i64::MAX)), Bound::Unbounded)]
fn int_ranges_without_integers_are_empty(#[case] lower: Bound<Num>, #[case] upper: Bound<Num>) {
    assert!(int_range(&lower, &upper).unwrap().is_empty());
}

#[test]
fn float_ranges_step_past_excluded_bounds() {
    let range = float_range(
        &Bound::Excluded(Num::Int(1)),
        &Bound::Excluded(Num::Float(2.0)),
    )
    .unwrap();
    assert_eq!(range.start().to_bits(), 1.0_f64.next_up().to_bits());
    assert_eq!(range.end().to_bits(), 2.0_f64.next_down().to_bits());
    assert!(
        float_range(
            &Bound::Excluded(Num::Float(1.0)),
            &Bound::Included(Num::Float(1.0))
        )
        .is_none()
    );
}
