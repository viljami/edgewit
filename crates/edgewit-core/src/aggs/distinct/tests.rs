use rstest::rstest;
use serde_json::Value;

use super::*;
use crate::error::told::told;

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

/// What OpenSearch's class says.
#[rstest]
#[case(1, 0xdd2f_ccc0_739b_d967)]
#[case(0x1234_5678_9abc_def0, 0xb0f5_2f14_4376_ce2e)]
#[case(u64::MAX, 0x7bae_9979_32ab_3f21)]
fn numbers_are_mixed_as_in_opensearch(#[case] number: u64, #[case] expected: u64) {
    assert_eq!(mix(number), expected);
}

/// The sketches of `v0` to `v299`, and of 0 to 299, that OpenSearch 3.10.1's rollup jobs kept.
#[test]
fn sketches_are_those_of_opensearch() {
    let kept: Vec<Value> = serde_json::from_str(include_str!("rollups.json")).unwrap();
    for row in kept {
        let mut distinct = Distinct::new(precision(row["precision_threshold"].as_u64().unwrap()));
        for n in 0..300 {
            distinct.insert(match row["values"].as_str() {
                Some("numbers") => Key::Long(n),
                _ => Key::Text(format!("v{n}").into()),
            });
        }
        let expected = Stored::of_text(row["sketch"].as_str().unwrap());
        let found = Stored::of_text(&distinct.text().unwrap());
        assert!(expected.is_some());
        assert_eq!(found, expected, "{row}");
    }
    assert_eq!(Distinct::new(4).text(), None);
}

/// The sketch of `keys`, as a document holds it.
fn sketch(range: std::ops::Range<i64>, precision: u32) -> Stored {
    Stored::of_text(&counted(range, precision).text().unwrap()).unwrap()
}

/// The two halves of the values of a sketch, which overlap, count as the values themselves.
#[rstest]
#[case::codes(10, 100, 100)]
#[case::codes_that_become_registers(10, 180, 180)]
#[case::codes_and_registers(10, 250, 40)]
#[case::registers(10, 400, 400)]
fn stored_sketches_merge(#[case] precision: u32, #[case] first: i64, #[case] second: i64) {
    let mut merged = Distinct::new(4);
    merged.add(sketch(0..first, precision));
    merged.add(sketch(first / 2..first / 2 + second, precision));
    let all = counted(0..first.max(first / 2 + second), precision);
    assert_eq!(
        Stored::of_text(&merged.text().unwrap()),
        Stored::of_text(&all.text().unwrap())
    );
    assert_eq!(merged.count(), all.count());

    let mut other = Distinct::new(precision);
    other.add(sketch(first / 2..first / 2 + second, precision));
    other.add(sketch(0..first, precision));
    assert_eq!(other.count(), all.count(), "the other way round");
}

/// A shard with a `keyword` beside one with sketches of it.
#[rstest]
#[case::few(50)]
#[case::many(500)]
fn values_and_sketches_merge(#[case] values: i64) {
    let all = counted(0..600, 10);
    let mut sketches = Distinct::new(10);
    sketches.add(sketch(values..600, 10));
    let mut both = counted(0..values, 10);
    both.merge(sketches.clone());
    assert_eq!(both.count(), all.count());
    sketches.merge(counted(0..values, 10));
    assert_eq!(sketches.count(), all.count());

    let mut few = Distinct::new(10);
    few.add(sketch(0..20, 10));
    few.merge(counted(10..30, 10));
    assert_eq!(few.count(), 30);
    few.insert(Key::Long(1));
    assert_eq!(few.count(), 31);
}

/// 2^25 codes are few enough that 49,152 different ones stand for some more hashes.
#[test]
fn codes_that_two_hashes_share_are_reckoned_with() {
    let mut distinct = Distinct::new(18);
    let codes = (1..=49_152).map(|code| code << 1).collect();
    distinct.add(Stored {
        precision: 18,
        held: Held::Codes(codes),
    });
    assert_eq!(distinct.count(), 49_188);
}

#[test]
fn sketches_of_different_precisions_do_not_merge() {
    let merge = |first: Distinct, second: Distinct| {
        let mut first = first;
        first.merge(second);
        stop::check().map(|()| first.count())
    };
    let mut five = Distinct::new(14);
    five.add(sketch(0..2, 5));
    let refused = merge(counted(0..2, 4), five.clone());
    assert_eq!(
        told(&refused.unwrap_err()),
        "search_phase_execution_exception  <- illegal_argument_exception Cannot merge HLL++ sketches with different \
         precision: 4 vs 5"
    );
    assert_eq!(
        merge(Distinct::new(4), five.clone()).unwrap(),
        2,
        "nothing merges with all"
    );
    assert_eq!(merge(five, Distinct::new(4)).unwrap(), 2);
}
