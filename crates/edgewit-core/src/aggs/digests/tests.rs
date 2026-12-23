use rstest::rstest;

use super::*;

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
