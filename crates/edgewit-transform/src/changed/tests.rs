use std::collections::BTreeSet;

use rstest::rstest;
use serde_json::json;

use super::{Made, in_buckets, page_size, written};
use crate::definition::Definition;

fn transform(page_size: u32, groups: usize) -> Definition {
    let groups: Vec<_> = (0..groups)
        .map(|number| json!({"terms": {"source_field": format!("f{number}")}}))
        .collect();
    let transform = json!({
        "schedule": {"interval": {"period": 1, "unit": "Minutes"}},
        "description": "", "source_index": "s", "target_index": "t", "page_size": page_size,
        "groups": groups, "data_selection_query": {"term": {"k": "a"}},
    });
    Definition::parse(&json!({ "transform": transform }), 0).unwrap()
}

/// A query may have 1024 clauses: one for each bucket and one for each of its groups.
#[rstest]
#[case(10, 1, 10)]
#[case(1000, 1, 512)]
#[case(1000, 3, 256)]
#[case(1, 3, 1)]
fn a_page_of_changed_buckets_fits_a_query(
    #[case] size: u32,
    #[case] groups: usize,
    #[case] expected: u32,
) {
    assert_eq!(page_size(&transform(size, groups)), expected);
}

#[test]
fn new_documents_are_found_by_their_sequence_numbers() {
    let transform = transform(1, 1);
    let query = |range| {
        json!({"bool": {
            "must": [{"term": {"k": "a"}}], "filter": [{"range": {"_seq_no": range}}]
        }})
    };
    let first = written(&transform, None, 7);
    assert_eq!(first, query(json!({"lte": 7})));
    let later = written(&transform, Some(7), 9);
    assert_eq!(later, query(json!({"gt": 7, "lte": 9})));
}

#[test]
fn a_query_finds_the_documents_of_several_buckets() {
    let keys = [json!({"f0": "a", "f1": 5}), json!({"f0": null, "f1": 6})];
    let dates = BTreeSet::from(["f1".to_owned()]);
    let time = |from: i64| json!({"range": {"f1": {"gte": from, "lt": from + 1, "format": "epoch_millis"}}});
    assert_eq!(
        in_buckets(&transform(1, 2), &keys, &dates),
        json!({"bool": {
            "must": [{"term": {"k": "a"}}],
            "should": [
                {"bool": {"filter": [{"term": {"f0": {"value": "a"}}}, time(5)], "must_not": []}},
                {"bool": {"filter": [time(6)], "must_not": [{"exists": {"field": "f0"}}]}},
            ],
            "minimum_should_match": 1,
        }})
    );
}

#[test]
fn a_bucket_is_made_once_in_a_run() {
    let bucket = |key: &str| json!({"key": {"f0": key}, "doc_count": 1});
    let mut made = Made::default();
    let first = made.take_new(vec![bucket("a"), bucket("b")]);
    assert_eq!(first, [json!({"f0": "a"}), json!({"f0": "b"})]);
    let second = made.take_new(vec![bucket("b"), bucket("c")]);
    assert_eq!(second, [json!({"f0": "c"})]);
}
