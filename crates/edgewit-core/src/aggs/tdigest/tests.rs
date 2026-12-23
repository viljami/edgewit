use rstest::rstest;

use super::*;

/// The oracle's answers (OpenSearch 3.10.1) for 200 distinct values and for 8 values.
fn percentiles(values: &[f64], percents: &[f64]) -> Vec<f64> {
    let mut shard = Digest::new(COMPRESSION);
    for value in values {
        shard.add(*value, 1.0);
    }
    let mut merged = reduce(&mut [shard], COMPRESSION);
    percents
        .iter()
        .map(|p| merged.quantile(p / 100.0))
        .collect()
}

#[test]
fn many_values_interpolate_as_opensearch_does() {
    let values: Vec<f64> = (0..200_i32)
        .map(|n| f64::from((n * 37) % 211 - 50))
        .collect();
    let got = percentiles(&values, &[1.0, 5.0, 25.0, 50.0, 75.0, 95.0, 99.0]);
    assert_eq!(
        got,
        [
            -48.0,
            -40.5,
            2.049_019_607_843_137,
            55.218_934_911_242_6,
            107.666_666_666_666_67,
            150.0,
            159.0
        ]
    );
}

#[rstest]
#[case::low(10.0, -1.0)]
#[case::median(50.0, 3.3)]
#[case::high(99.9, 100.0)]
fn few_values_step_between_samples(#[case] percent: f64, #[case] expected: f64) {
    let values = [1.5, 2.5, 10.0, 7.25, 0.1, 100.0, -1.0, 3.3];
    assert_eq!(percentiles(&values, &[percent]), [expected]);
}

#[test]
fn an_empty_digest_has_no_quantiles() {
    assert!(percentiles(&[], &[50.0])[0].is_nan());
}
