use rstest::rstest;

use super::*;

#[test]
fn a_bucket_without_a_list_stays() {
    let mut bucket = json!({"doc_count": 1});
    assert_eq!(take(&mut bucket), None);
    assert_eq!(bucket, json!({"doc_count": 1}));
}

#[rstest]
#[case::nothing(json!([]), json!({"match_none": {}}))]
#[case::two(
    json!([
        {"key": "a", "ids": {"buckets": [{"key": "1"}, {"key": "2"}]}},
        {"key": "b", "ids": {"buckets": [{"key": "1"}]}},
    ]),
    json!({"bool": {"should": [
        {"bool": {"filter": [{"term": {"_index": "a"}}, {"ids": {"values": ["1", "2"]}}]}},
        {"bool": {"filter": [{"term": {"_index": "b"}}, {"ids": {"values": ["1"]}}]}},
    ]}})
)]
fn the_list_is_a_query(#[case] indices: Value, #[case] query: Value) {
    let mut bucket = json!({"doc_count": 3, "_picked": {"buckets": indices}});
    assert_eq!(take(&mut bucket), Some(query));
    assert_eq!(bucket, json!({"doc_count": 3}));
}
