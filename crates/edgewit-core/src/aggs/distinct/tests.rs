use rstest::rstest;

use super::*;

fn keys(range: std::ops::Range<i64>) -> impl Iterator<Item = Key> {
    range.map(|n| Key::Text(format!("value-{n}").into()))
}

fn counted(range: std::ops::Range<i64>, precision: u32) -> Distinct {
    let mut distinct = Distinct::new(precision);
    keys(range).for_each(|key| distinct.insert(key));
    distinct
}

/// How far `count` is from `truth`, as a fraction of it.
fn error(count: u64, truth: u64) -> f64 {
    let (count, truth) = (
        to_f64(i64::try_from(count).unwrap()),
        to_f64(i64::try_from(truth).unwrap()),
    );
    (count - truth).abs() / truth
}

// OpenSearch's `HyperLogLogPlusPlus.precisionFromThreshold`.
#[rstest]
#[case::zero(0, 4)]
#[case::smallest(1, 4)]
#[case::hundred(100, 10)]
#[case::default(DEFAULT_THRESHOLD, 14)]
#[case::largest_documented(40_000, 18)]
#[case::past_the_maximum(1_000_000, 18)]
fn precision_follows_opensearch(#[case] threshold: u64, #[case] expected: u32) {
    assert_eq!(precision(threshold), expected);
}

#[rstest]
#[case::smallest(4, 3)]
#[case::default(14, 3072)]
#[case::largest(18, 49_152)]
fn exact_limit_is_opensearchs_linear_counting_limit(#[case] precision: u32, #[case] limit: usize) {
    assert_eq!(exact_limit(precision), limit);
}

#[test]
fn counts_are_exact_up_to_the_limit() {
    let limit = exact_limit(14);
    let distinct = counted(0..i64::try_from(limit).unwrap(), 14);
    assert!(matches!(distinct, Distinct::Exact { .. }));
    assert_eq!(distinct.count(), u64::try_from(limit).unwrap());
}

#[test]
fn repeated_values_count_once() {
    let mut distinct = counted(0..100, 14);
    keys(0..100).for_each(|key| distinct.insert(key));
    assert_eq!(distinct.count(), 100);
}

#[rstest]
#[case::just_past_the_limit(3_073)]
#[case::ten_thousand(10_000)]
#[case::a_hundred_thousand(100_000)]
#[case::a_million(1_000_000)]
fn past_the_limit_a_fixed_size_sketch_estimates(#[case] truth: i64) {
    let distinct = counted(0..truth, 14);
    let Distinct::Sketch(sketch) = &distinct else {
        panic!("still exact at {truth} values");
    };
    assert_eq!(sketch.registers.len(), 1 << 14);
    let count = distinct.count();
    // Four standard errors (1.04 / sqrt(2^14) is 0.8%).
    assert!(
        error(count, truth.cast_unsigned()) < 0.033,
        "{count} for {truth}"
    );
}

#[test]
fn merging_exact_states_stays_exact_until_the_limit() {
    let mut distinct = counted(0..2_000, 14);
    distinct.merge(counted(1_000..3_000, 14));
    assert_eq!(distinct.count(), 3_000);
    distinct.merge(counted(3_000..4_000, 14));
    assert!(matches!(distinct, Distinct::Sketch(_)));
    assert!(error(distinct.count(), 4_000) < 0.033);
}

#[test]
fn merged_sketches_estimate_the_union() {
    let mut exact_first = counted(0..20, 14);
    exact_first.merge(counted(0..60_000, 14));
    let mut sketch_first = counted(30_000..100_000, 14);
    sketch_first.merge(counted(0..60_000, 14));
    assert!(error(exact_first.count(), 60_000) < 0.033);
    assert!(error(sketch_first.count(), 100_000) < 0.033);
    // Merging in either order gives the same registers.
    let mut other_order = counted(0..60_000, 14);
    other_order.merge(counted(30_000..100_000, 14));
    let (Distinct::Sketch(a), Distinct::Sketch(b)) = (&sketch_first, &other_order) else {
        panic!("not sketches");
    };
    assert_eq!(a, b);
}

#[test]
fn numbers_and_keywords_are_hashed() {
    let mut distinct = Distinct::new(4);
    for n in 0..2_000 {
        distinct.insert(Key::Long(n));
        distinct.insert(Key::Double(to_f64(n) + 0.5));
    }
    // Precision 4 has a 26% standard error: this only checks that both kinds spread over the registers.
    assert!(error(distinct.count(), 4_000) < 0.8, "{}", distinct.count());
}

// Reference values of MurmurHash3_x64_128 with seed 0 (first 64 bits), as Guava and OpenSearch compute them.
#[rstest]
#[case::empty("", 0)]
#[case::short("hello", 0xcbd8_a7b3_41bd_9b02)]
#[case::one_block_and_a_tail("The quick brown fox jumps over the lazy dog", 0xe34b_bc7b_bc07_1b6c)]
fn murmur3_matches_the_reference(#[case] text: &str, #[case] expected: u64) {
    assert_eq!(murmur3(text.as_bytes()), expected);
}
