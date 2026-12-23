use rstest::rstest;

use super::*;

#[rstest]
#[case::min(&[3, -1, 2], SortMode::Min, -1)]
#[case::max(&[3, -1, 2], SortMode::Max, 3)]
#[case::sum(&[3, -1, 2], SortMode::Sum, 4)]
#[case::sum_wraps(&[i64::MAX, 5], SortMode::Sum, -9_223_372_036_854_775_804)]
#[case::avg_rounds_half_up(&[1, 2], SortMode::Avg, 2)]
#[case::avg_rounds_a_negative_half_up(&[-3, -2], SortMode::Avg, -2)]
#[case::avg_rounds_down(&[1, 1, 2], SortMode::Avg, 1)]
#[case::avg_of_one_is_exact(&[9_007_199_254_740_993], SortMode::Avg, 9_007_199_254_740_993)]
#[case::median(&[9, 1, 5], SortMode::Median, 5)]
#[case::median_of_two(&[-2, -3], SortMode::Median, -2)]
#[case::median_of_four(&[9, 1, 4, 6], SortMode::Median, 5)]
#[case::median_of_one_is_exact(&[9_007_199_254_740_993], SortMode::Median, 9_007_199_254_740_993)]
#[case::median_of_two_large(
    &[9_007_199_254_740_993, 9_007_199_254_740_993],
    SortMode::Median,
    9_007_199_254_740_992
)]
fn whole_numbers(#[case] values: &[i64], #[case] mode: SortMode, #[case] expected: i64) {
    assert_eq!(whole(values.iter().copied(), mode), Some(expected));
}

#[rstest]
#[case::min(&[3.5, -1.0, 2.0], SortMode::Min, -1.0)]
#[case::max(&[3.5, -1.0, 2.0], SortMode::Max, 3.5)]
#[case::sum(&[3.5, -1.0, 2.0], SortMode::Sum, 4.5)]
#[case::avg(&[1.0, 2.0], SortMode::Avg, 1.5)]
#[case::median(&[9.0, 1.0, 5.5], SortMode::Median, 5.5)]
#[case::median_of_two(&[2.0, 1.0], SortMode::Median, 1.5)]
fn decimal_numbers(#[case] values: &[f64], #[case] mode: SortMode, #[case] expected: f64) {
    let found = decimal(values.iter().copied(), mode).unwrap();
    assert!((found - expected).abs() < f64::EPSILON, "{found}");
}

#[test]
fn no_values_make_none() {
    for mode in [
        SortMode::Min,
        SortMode::Max,
        SortMode::Sum,
        SortMode::Avg,
        SortMode::Median,
    ] {
        assert_eq!(whole(std::iter::empty(), mode), None);
        assert_eq!(decimal(std::iter::empty(), mode), None);
    }
}
