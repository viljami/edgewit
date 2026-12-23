use rstest::rstest;

use super::{Factor, half};

/// Expected values from OpenSearch 3.10.1's doc values, or from the limits of the format (IEEE 754 binary16).
#[rstest]
#[case::whole(2.0, Some(2.0))]
#[case::rounded_down(0.1, Some(0.099_975_585_937_5))]
#[case::rounded_up(79.99, Some(80.0))]
#[case::negative(-79.99, Some(-80.0))]
#[case::a_tie_goes_to_the_even(2049.0, Some(2048.0))]
#[case::a_tie_goes_up_to_the_even(2051.0, Some(2052.0))]
#[case::largest(65504.0, Some(65504.0))]
#[case::rounds_to_the_largest(65519.0, Some(65504.0))]
#[case::rounds_past_the_largest(65520.0, None)]
#[case::far_past(1e30, None)]
#[case::infinite(f32::INFINITY, None)]
#[case::not_a_number(f32::NAN, None)]
#[case::smallest_normal(6.103_515_6e-5, Some(6.103_515_625e-5))]
#[case::below_normal(1e-5, Some(1.001_358_032_226_562_5e-5))]
#[case::smallest(5.960_464_5e-8, Some(5.960_464_477_539_063e-8))]
#[case::too_small(1e-9, Some(0.0))]
#[case::zero(0.0, Some(0.0))]
fn a_half_float_has_eleven_bits(#[case] value: f32, #[case] expected: Option<f64>) {
    assert_eq!(half(value), expected);
}

#[rstest]
#[case::nearest(100.0, 79.994, 7999)]
#[case::a_half_goes_up(10.0, 0.25, 3)]
#[case::a_negative_half_goes_up(10.0, -0.25, -2)]
#[case::just_below_a_half(1.0, 0.499_999_999_999_999_94, 0)]
#[case::factor_below_one(0.5, 5.0, 3)]
#[case::past_a_long(100.0, 1e300, i64::MAX)]
#[case::past_a_negative_long(100.0, -1e300, i64::MIN)]
fn a_scaled_float_is_a_whole_number_of_steps(
    #[case] factor: f64,
    #[case] value: f64,
    #[case] steps: i64,
) {
    assert_eq!(Factor::new(factor).unwrap().steps(value), steps);
}

/// Doc values multiply by the inverse of the factor and `fields` divides, which differ in the last digit.
#[test]
fn a_scaled_float_comes_back_in_two_ways() {
    let factor = Factor::new(10.0).unwrap();

    assert_eq!(factor.round(0.31).to_string(), "0.30000000000000004");
    assert_eq!(factor.shown(0.31).to_string(), "0.3");
}

#[rstest]
#[case::zero(0.0)]
#[case::negative(-1.0)]
#[case::infinite(f64::INFINITY)]
#[case::not_a_number(f64::NAN)]
fn a_factor_is_above_zero(#[case] factor: f64) {
    assert_eq!(Factor::new(factor), None);
}

#[test]
fn a_factor_is_one_by_default() {
    assert_eq!(Factor::new(1.0), Some(Factor::default()));
}
