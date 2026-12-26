use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::aggs::tests::{cause, kind_of};

/// A digest of `compression` with each of `values`.
fn digest(values: impl IntoIterator<Item = f64>, compression: f64) -> Digest {
    let mut digest = Digest::new(compression);
    for value in values {
        digest.add(value, 1.0);
    }
    digest
}

/// The oracle's answers (OpenSearch 3.10.1's `TDigestState`) for the numbers 0 to 999 of which every 7th is left out.
#[rstest]
#[case::below(-1.0, 0.0)]
#[case::the_least(1.0, 0.058_343_057_176_196_03)]
#[case::after_the_least(1.5, 0.116_686_114_352_392_05)]
#[case::among_the_least(20.5, 2.061_454_686_892_26)]
#[case::middle(500.0, 50.007_598_649_730_355)]
#[case::high(900.0, 90.015_558_148_580_31)]
#[case::before_the_greatest(998.5, 99.883_313_885_647_61)]
#[case::the_greatest(999.0, 99.941_656_942_823_81)]
#[case::above(1000.0, 100.0)]
fn ranks_among_many_values(#[case] value: f64, #[case] expected: f64) {
    let values = (0..1000_i32).filter(|n| n % 7 > 0).map(f64::from);
    let mut digest = digest(values, 100.0);
    let got = rank(&mut digest, value);
    assert!((got - expected).abs() < 1e-12, "{got}");
}

#[rstest]
#[case::between_single_values(1.5, 25.0)]
#[case::at_the_greatest(3.0, 87.5)]
#[case::at_a_repeated_value(2.0, 50.0)]
fn ranks_among_a_few_values(#[case] value: f64, #[case] expected: f64) {
    let mut digest = digest([1.0, 2.0, 2.0, 3.0], 100.0);
    assert_eq!(rank(&mut digest, value).to_bits(), expected.to_bits());
}

#[test]
fn one_value_has_half_of_itself_below() {
    let mut one = digest([7.0], 100.0);
    assert_eq!(rank(&mut one, 7.0).to_bits(), 50.0_f64.to_bits());
}

#[test]
fn nothing_has_no_numbers() {
    let mut none = Digest::new(100.0);
    assert!(none.cdf(1.0).is_nan());
    assert!(shown(&mut none, true, 1.0).is_nan());
    assert!(shown(&mut none, false, 50.0).is_nan());
    assert!(deviation(&mut [none], 1000.0).is_nan());
}

#[rstest]
#[case::one_shard(0)]
#[case::two_shards(2)]
fn the_deviation_ignores_an_outlier(#[case] split: usize) {
    let values = [1.0, 2.0, 3.0, 4.0, 100.0];
    let (first, second) = values.split_at(split);
    let mut shards: Vec<Digest> = [first, second]
        .into_iter()
        .filter(|values| !values.is_empty())
        .map(|values| digest(values.iter().copied(), 1000.0))
        .collect();
    let got = deviation(&mut shards, 1000.0);
    assert_eq!(got.to_bits(), 1.0_f64.to_bits());
}

/// `body` on a field, as an aggregation `x`.
fn read(name: &str, mut body: Value) -> Result<AggKind, IndexError> {
    body["field"] = json!("n");
    kind_of(name, &body)
}

#[rstest]
#[case::default(json!({}), Sketch::Digest(COMPRESSION), &PERCENTS)]
#[case::none(json!({"tdigest": {"compression": 0}}), Sketch::Digest(0.0), &PERCENTS)]
#[case::given(json!({"tdigest": {"compression": 7}, "percents": ["50", 1]}), Sketch::Digest(7.0), &[1.0, 50.0])]
#[case::histogram(json!({"hdr": {}}), Sketch::Hdr(3), &PERCENTS)]
#[case::histogram_with_all_digits(json!({"hdr": {"number_of_significant_value_digits": "5"}}), Sketch::Hdr(5), &PERCENTS)]
#[case::histogram_with_a_part_of_a_digit(json!({"hdr": {"number_of_significant_value_digits": 2.5}}), Sketch::Hdr(2), &PERCENTS)]
fn percentiles_are_read(#[case] body: Value, #[case] sketch: Sketch, #[case] percents: &[f64]) {
    let expected = AggKind::Percentiles {
        of: percents.to_vec(),
        is_ranks: false,
        keyed: true,
        sketch,
    };
    assert_eq!(read("percentiles", body).unwrap(), expected);
}

#[test]
fn the_compression_of_a_deviation_is_read() {
    let kind = read("median_absolute_deviation", json!({"compression": 0.5})).unwrap();
    let expected = AggKind::MedianAbsoluteDeviation { compression: 0.5 };
    assert_eq!(kind, expected);
}

/// OpenSearch 3.10.1's last reason.
#[rstest]
#[case::less_than_none("percentiles", json!({"tdigest": {"compression": -1}}), "[compression] must be greater than or equal to 0. Found [-1.0]")]
#[case::unknown_inside("percentiles", json!({"tdigest": {"x": 1}}), "[tdigest] unknown field [x]")]
#[case::negative_digits("percentiles", json!({"hdr": {"number_of_significant_value_digits": -1}}), "[numberOfSignificantValueDigits] must be between 0 and 5")]
#[case::too_many_digits("percentile_ranks", json!({"hdr": {"number_of_significant_value_digits": 6}}), "[numberOfSignificantValueDigits] must be between 0 and 5")]
#[case::digits_in_words("percentiles", json!({"hdr": {"number_of_significant_value_digits": "x"}}), "For input string: \"x\"")]
#[case::no_digits("percentiles", json!({"hdr": {"number_of_significant_value_digits": null}}), "[hdr] number_of_significant_value_digits doesn't support values of type: VALUE_NULL")]
#[case::unknown_in_hdr("percentiles", json!({"hdr": {"digits": 1}}), "[hdr] unknown field [digits]")]
#[case::both("percentiles", json!({"hdr": {}, "tdigest": {}}), "Only one percentiles method should be declared.")]
#[case::no_object("percentiles", json!({"hdr": 3}), "[percentiles] hdr doesn't support values of type: VALUE_NUMBER")]
#[case::no_deviation("median_absolute_deviation", json!({"compression": 0}), "[compression] must be greater than 0. Found [0.0] in [x]")]
#[case::unknown_deviation("median_absolute_deviation", json!({"x": 1}), "[median_absolute_deviation] unknown field [x]")]
fn a_digest_that_cannot_be_is_refused(
    #[case] name: &str,
    #[case] body: Value,
    #[case] reason: &str,
) {
    let cause = cause(read(name, body));
    assert!(cause.ends_with(reason), "{cause}");
}
