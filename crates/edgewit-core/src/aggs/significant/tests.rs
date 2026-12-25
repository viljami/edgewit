use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::aggs::state::Bucket;
use crate::aggs::tests::{agg, cause, kind_of};

fn significant(options: &Value) -> Significant {
    let mut body = json!({"field": "x"});
    let fields = body.as_object_mut().unwrap();
    fields.extend(options.as_object().unwrap().clone());
    match kind_of(NAME, &body) {
        Ok(AggKind::Significant(asked)) => *asked,
        other => panic!("{other:?}"),
    }
}

/// A shard sends more than are shown: three for two, ten more, and all that twice.
#[rstest]
#[case::by_default(json!({}), 50)]
#[case::of_many(json!({"size": 101}), 322)]
#[case::as_asked(json!({"size": 101, "shard_size": 7}), 7)]
fn how_many_values_a_shard_sends(#[case] options: Value, #[case] expected: usize) {
    assert_eq!(significant(&options).shard_size(), expected);
}

#[rstest]
#[case::size("size", 0, "[size] must be greater than 0. Found [0] in [x]")]
#[case::shard_size(
    "shard_size",
    0,
    "[shardSize] must be greater than  0. Found [0] in [x]"
)]
#[case::min_doc_count(
    "min_doc_count",
    -1,
    "[minDocCount] must be greater than or equal to 0. Found [-1] in [x]"
)]
#[case::shard_min_doc_count(
    "shard_min_doc_count",
    -1,
    "[shardMinDocCount] must be greater than or equal to 0. Found [-1] in [x]"
)]
fn a_count_that_is_too_low_is_refused(#[case] name: &str, #[case] count: i64, #[case] why: &str) {
    let refused = kind_of(NAME, &json!({"field": "x", name: count}));
    assert_eq!(cause(refused), why);
}

#[rstest]
#[case::size("size", 1)]
#[case::shard_size("shard_size", 1)]
#[case::min_doc_count("min_doc_count", 0)]
#[case::shard_min_doc_count("shard_min_doc_count", 0)]
fn the_least_count_is_taken(#[case] name: &str, #[case] count: i64) {
    significant(&json!({name: count}));
}

#[test]
fn patterns_have_the_length_the_index_allows() {
    let limits = Limits::default();
    let asked = significant(&json!({"include": "a".repeat(2000)}));
    assert!(asked.check(&limits).is_err());
    assert!(significant(&json!({"include": "a"})).check(&limits).is_ok());
    assert!(significant(&json!({})).check(&limits).is_ok());
}

/// The counts of all shards that have the field add up; one without it adds nothing.
#[test]
fn shards_come_together() {
    let agg = agg(NAME, &json!({"field": "x"})).unwrap();
    let found = |documents, background, count, with| {
        let mut found = Found {
            documents,
            background,
            ..Found::default()
        };
        let key = Key::Text("a".into());
        found
            .buckets
            .bucket(key.clone(), || Bucket::new(&[], false))
            .count = count;
        found.counts.insert(key, with);
        found
    };
    let mut all = Found::default();
    all.merge(found(5, Some(20), 2, 3), &agg);
    all.merge(Found::default(), &agg);
    all.merge(found(7, Some(30), 4, 6), &agg);

    assert_eq!((all.documents, all.background), (12, Some(50)));
    assert_eq!(all.counts, BTreeMap::from([(Key::Text("a".into()), 9)]));
    let counts: Vec<u64> = all.buckets.iter().map(|(_, bucket)| bucket.count).collect();
    assert_eq!(counts, [6]);
}

/// While a shard collects, no bucket has a background yet. One whose texts could not be read makes the other unread.
#[test]
fn buckets_of_a_shard_come_together() {
    let agg = agg(NAME, &json!({"field": "x"})).unwrap();
    let found = |documents, count, is_unread| {
        let mut found = Found {
            documents,
            is_unread,
            ..Found::default()
        };
        let bucket = || Bucket::new(&[], true);
        found.buckets.bucket(Key::Long(1), bucket).count = count;
        found
    };
    let mut all = found(3, 1, false);
    all.merge(found(4, 2, true), &agg);
    all.merge(found(5, 0, false), &agg);

    assert_eq!((all.documents, all.background), (12, None));
    assert!(all.is_unread);
    let counts: Vec<u64> = all.buckets.iter().map(|(_, bucket)| bucket.count).collect();
    assert_eq!(counts, [3]);
}
