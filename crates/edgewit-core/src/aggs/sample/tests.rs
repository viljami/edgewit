use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::aggs::{
    keyed::Keyed,
    state::Bucket,
    tests::{agg, kind_of},
};

fn sampler(size: usize, each: Option<usize>) -> Sampler {
    Sampler {
        size,
        each,
        hint: None,
    }
}

/// A document at `at` with `score` and the number `key`.
fn pick((at, score, key): (u64, Score, i64)) -> Pick {
    Pick {
        score,
        at,
        segment: 0,
        doc: 0,
        object: None,
        key: Some(Key::Long(key)),
    }
}

/// Where the documents of `sample` are.
fn places(sample: &Sample) -> Vec<u64> {
    sample.picks.iter().map(|pick| pick.at).collect()
}

#[rstest]
#[case::the_best(sampler(2, None), &[(0, 1.0, 7), (1, 3.0, 7), (2, 2.0, 7)], &[1, 2])]
#[case::the_first_of_equals(sampler(2, None), &[(5, 1.0, 7), (3, 1.0, 7), (4, 1.0, 7)], &[3, 4])]
#[case::one_of_each(sampler(3, Some(1)), &[(0, 1.0, 7), (1, 3.0, 7), (2, 2.0, 8)], &[1, 2])]
#[case::two_of_each(sampler(9, Some(2)), &[(0, 1.0, 7), (1, 3.0, 7), (2, 2.0, 7), (3, 0.5, 8)], &[1, 2, 3])]
#[case::none_of_each(sampler(9, Some(0)), &[(0, 1.0, 7)], &[])]
#[case::fewer_than_it_takes(sampler(9, None), &[(0, 1.0, 7)], &[0])]
fn the_best_documents_are_chosen(
    #[case] asked: Sampler,
    #[case] found: &[(u64, Score, i64)],
    #[case] expected: &[u64],
) {
    let mut sample = Sample::default();
    for one in found {
        sample.add(&asked, pick(*one));
    }
    sample.choose(&asked);
    assert_eq!(places(&sample), expected);
}

/// Whenever twice as many are held as a sample takes, and at least [`HELD`], the best are chosen among them.
#[rstest]
#[case::small(sampler(3, None), HELD, 3)]
#[case::small_and_not_yet(sampler(3, None), HELD - 1, HELD - 1)]
#[case::large(sampler(HELD, None), 2 * HELD, HELD)]
#[case::large_and_not_yet(sampler(HELD, None), 2 * HELD - 1, 2 * HELD - 1)]
fn few_documents_are_held(#[case] asked: Sampler, #[case] found: usize, #[case] held: usize) {
    let mut sample = Sample::default();
    for at in 0..u64::try_from(found).unwrap() {
        sample.add(&asked, pick((at, 1.0, 0)));
    }
    assert_eq!(sample.picks.len(), held);
}

/// Once a sample is full, what comes after its last document need not be looked at.
#[test]
fn the_last_of_a_full_sample_is_known() {
    let mut sample = Sample::default();
    let asked = sampler(2, None);
    sample.add(&asked, pick((4, 1.0, 0)));
    sample.choose(&asked);
    assert_eq!(sample.last, None);
    sample.add(&asked, pick((5, 0.5, 0)));
    sample.choose(&asked);
    assert_eq!(sample.last, Some((0.5, 5, None)));
}

#[test]
fn samples_of_buckets_that_become_one_come_together() {
    let agg = agg(NAME, &json!({"shard_size": 2})).unwrap();
    let asked = sampler(2, None);
    let of = |found: [(u64, Score, i64); 2]| {
        let mut sample = Sample::default();
        for one in found {
            sample.add(&asked, pick(one));
        }
        sample
    };
    let mut one = of([(0, 1.0, 0), (1, 4.0, 0)]);
    let mut other = of([(2, 3.0, 0), (3, 2.0, 0)]);
    other.is_ambiguous = true;
    one.merge(other, &agg);
    one.choose(&asked);
    assert_eq!(places(&one), [1, 2]);
    assert!(one.is_ambiguous);
}

#[rstest]
#[case::whole(json!(5), 5)]
#[case::a_fraction(json!(5.7), 5)]
#[case::below_zero(json!(-1), 0)]
fn the_size_of_a_sample(#[case] given: Value, #[case] expected: usize) {
    let AggKind::Sampler(asked) = kind_of(NAME, &json!({"shard_size": given})).unwrap() else {
        panic!("no sampler");
    };
    assert_eq!(asked, sampler(expected, None));
}

#[test]
fn the_least_of_a_diversified_sample_is_none_of_each_value() {
    let body = json!({"field": "x", "max_docs_per_value": 0});
    let AggKind::Sampler(asked) = kind_of(DIVERSIFIED, &body).unwrap() else {
        panic!("no sampler");
    };
    assert_eq!(asked, sampler(SIZE, Some(0)));
}

/// The places of the buckets of a `terms` whose samples are looked at, of 1,002 where the first and the last have two
/// documents and the others one.
#[rstest]
#[case::by_count(json!({}), Some(json!([999, 1000])))]
#[case::the_last_keys_first(json!({"order": [{"_count": "desc"}, {"_key": "desc"}]}), Some(json!([1, 2])))]
#[case::so_many_shown(json!({"size": 101}), None)]
#[case::by_key(json!({"order": {"_key": "asc"}}), None)]
#[case::the_fewest_first(json!({"order": {"_count": "asc"}}), None)]
#[case::by_a_metric(json!({"order": [{"_count": "desc"}, {"m": "desc"}]}), None)]
fn buckets_that_cannot_be_shown_need_no_sample(
    #[case] more: Value,
    #[case] left_out: Option<Value>,
) {
    let mut asked = json!({"field": "n"});
    asked
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    let agg = agg("terms", &asked).unwrap();
    let mut buckets = Keyed::default();
    for n in 0..1002 {
        let bucket = buckets.bucket(Key::Long(n), || Bucket::new(&[], true));
        bucket.count = if n == 0 || n == 1001 { 2 } else { 1 };
    }
    let leading = leading(&agg, &State::Buckets(buckets));
    let rest = leading.map(|places| {
        (0..1002)
            .filter(|place| !places.contains(place))
            .collect::<Value>()
    });
    assert_eq!(rest, left_out);
}

/// OpenSearch 3.10.1 answers with an empty sample.
#[test]
fn a_field_that_no_document_has_needs_nothing_inside() {
    let plan = |body: Value| {
        let sampler = agg(DIVERSIFIED, &body).unwrap();
        crate::aggs::plan::resolve(&[sampler], &crate::mapping::Mappings::default(), None)
            .map(|_| ())
    };
    assert_eq!(plan(json!({"field": "zz"})), Ok(()));
    let refused = plan(json!({"field": "zz", "missing": 1})).unwrap_err();
    assert!(
        refused.reason.contains("must be used with child"),
        "{}",
        refused.reason
    );
}
