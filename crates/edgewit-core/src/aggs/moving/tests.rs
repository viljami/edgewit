use super::{call, ewma, linear_weighted_avg, unweighted_avg};

#[test]
fn averages_skip_nan_and_are_nan_when_empty() {
    assert!((unweighted_avg(&[1.0, f64::NAN, 3.0]) - 2.0).abs() < 1e-9);
    assert!(unweighted_avg(&[]).is_nan());
    // OpenSearch's total weight starts at 1: (3*1 + 6*2) / (1 + 1 + 2).
    assert!((linear_weighted_avg(&[3.0, 6.0]) - 3.75).abs() < 1e-9);
    assert!(linear_weighted_avg(&[]).is_nan());
    assert!((ewma(&[2.0, 4.0], 0.5) - 3.0).abs() < 1e-9);
}

#[test]
fn sum_of_nothing_is_zero() {
    assert!(call("sum", &[], f64::NAN).abs() < 1e-9);
    assert!((call("min", &[3.0, 1.0], f64::NAN) - 1.0).abs() < 1e-9);
}
