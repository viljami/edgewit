use super::*;
use crate::aggs::values::to_f64;
use crate::aggs::{keyed::Keyed, values::Key};

#[test]
fn kahan_sums_keep_the_lost_low_bits() {
    let mut sum = Kahan::default();
    for x in [1e16, 1.0, 1.0, -1e16] {
        sum.add(x);
    }
    assert_eq!(sum.value.to_bits(), 2.0_f64.to_bits());
}

#[test]
fn a_whole_sum_adds_whole_numbers_exactly() {
    let mut whole = Kahan::default();
    whole.add(12.0);
    assert!(whole.exact_whole());
    let mut fraction = Kahan::default();
    fraction.add(0.5);
    assert!(!fraction.exact_whole());
    let mut huge = Kahan::default();
    huge.add(9.1e15);
    assert!(!huge.exact_whole());
}

#[test]
fn whole_numbers_summed_at_once_match_one_at_a_time() {
    let values: Vec<i64> = (0..5000).map(|n| (n * 7919) % 100_003 - 40_000).collect();
    let mut stepwise = Kahan::default();
    for &x in &values {
        stepwise.add(to_f64(x));
    }
    let mut whole = Kahan::default();
    assert!(whole.exact_whole());
    whole.value += to_f64(values.iter().sum::<i64>());
    assert_eq!(whole, stepwise);
}

/// A node of an older release sends no state for the aggregations it does not know, at the top or inside a bucket.
#[test]
fn states_that_leave_an_aggregation_out_do_not_fit() {
    let text = r#"{"aggs": {"t": {"filter": {"match_all": {}}, "aggs": {
        "a": {"sum": {"field": "n"}}, "b": {"sum": {"field": "n"}}
    }}}}"#;
    let node = crate::json_tree::parse(text).unwrap();
    let aggs = crate::aggs::parse(node.fields().unwrap().first().unwrap()).unwrap();
    let mut states = State::all(&aggs, true);
    assert!(State::fit(&states, &aggs));
    assert!(!State::fit(&[], &aggs));

    let mut buckets = Keyed::default();
    let bucket = buckets.bucket(Key::Long(1), || Bucket::new(&aggs[0].subs, true));
    bucket.subs.pop();
    assert!(!State::fit(&[State::Buckets(buckets)], &aggs));

    let State::Ranges(buckets) = &mut states[0] else {
        panic!("one bucket");
    };
    buckets[0].subs.pop();
    assert!(!State::fit(&states, &aggs));
}
