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
