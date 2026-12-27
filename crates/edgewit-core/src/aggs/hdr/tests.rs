use rstest::rstest;
use serde_json::json;

use super::*;

fn histogram(digits: u8, values: &[f64]) -> Hdr {
    let mut histogram = Hdr::new(digits);
    for value in values {
        histogram.add(*value);
    }
    histogram
}

const SPREAD: [f64; 5] = [1000.0, 1001.0, 1002.0, 1003.0, 1.5];

/// What `DoubleHistogram` of `HdrHistogram` 2.2.2 says for the percents 0, 1, 50, 75 and 100.
#[rstest]
#[case::one(3, &[5.0], [5.0, 5.0, 5.0, 5.0, 5.0])]
#[case::one_coarse(0, &[5.0], [4.0, 4.0, 4.0, 4.0, 4.0])]
#[case::zeros(3, &[0.0, -0.0, 3.0], [0.0, 0.0, 0.0, 3.0, 3.0])]
#[case::parts(0, &[0.1, 0.2, 0.3, 1234.5], [0.0625, 0.0625, 0.1875, 0.4375, 2047.9375])]
#[case::parts_fine(3, &[0.1, 0.2, 0.3, 1234.5], [0.099_975_585_937_5, 0.099_975_585_937_5, 0.200_012_207_031_25, 0.299_987_792_968_75, 1_234.999_938_964_843_8])]
#[case::spread(2, &SPREAD, [1.5, 1.5, 1_003.992_187_5, 1_003.992_187_5, 1_003.992_187_5])]
#[case::spread_fine(5, &SPREAD, [1.5, 1.5, 1_001.003_898_620_605_5, 1_002.003_898_620_605_5, 1_003.003_898_620_605_5])]
fn a_value_is_the_last_of_its_bucket(
    #[case] digits: u8,
    #[case] values: &[f64],
    #[case] expected: [f64; 5],
) {
    let histogram = histogram(digits, values);
    let values = [0.0, 1.0, 50.0, 75.0, 100.0].map(|percent| histogram.value(percent));
    assert_eq!(json!(values), json!(expected));
}

/// And how many percent are at or below 0, 0.2, 1, 7.5, 1001 and 1e12.
#[rstest]
#[case::zeros(3, &[0.0, 0.0, 3.0], [200.0 / 3.0, 200.0 / 3.0, 200.0 / 3.0, 100.0, 100.0, 100.0])]
#[case::parts(3, &[0.1, 0.2, 0.3, 1234.5], [0.0, 50.0, 75.0, 75.0, 75.0, 100.0])]
#[case::spread(0, &SPREAD, [0.0, 0.0, 20.0, 20.0, 100.0, 100.0])]
#[case::spread_fine(3, &SPREAD, [0.0, 0.0, 0.0, 20.0, 60.0, 100.0])]
fn a_rank_counts_the_bucket_of_its_value(
    #[case] digits: u8,
    #[case] values: &[f64],
    #[case] expected: [f64; 6],
) {
    let histogram = histogram(digits, values);
    let ranks = [0.0, 0.2, 1.0, 7.5, 1001.0, 1e12].map(|value| histogram.rank(value));
    assert_eq!(json!(ranks), json!(expected));
}

/// OpenSearch fails for values that are so far apart, and for a rank below zero.
#[test]
fn any_values_fit() {
    let histogram = histogram(3, &[1e-9, 1.0, 1e300]);
    let found = [
        histogram.value(0.0),
        histogram.value(50.0),
        histogram.rank(-1.0),
    ];
    let expected = [9.995_346_772_484_481e-10, 1.000_976_562_499_090_5, 0.0];
    assert_eq!(json!(found), json!(expected));
}

#[test]
fn nothing_has_no_value_and_no_rank() {
    let histogram = Hdr::new(DIGITS);
    assert!(histogram.value(50.0).is_nan() && histogram.rank(1.0).is_nan());
}

#[test]
fn shards_count_together() {
    let mut first = histogram(3, &SPREAD[..2]);
    first.merge(histogram(3, &SPREAD[2..]));
    assert_eq!(first, histogram(3, &SPREAD));
    assert_eq!(first.kept_bytes(), size_of::<Hdr>() + 5 * BUCKET);
}

/// More digits than are ever asked for are as the most.
#[test]
fn digits_have_an_end() {
    assert_eq!(Hdr::new(200), Hdr::new(MOST_DIGITS));
}
