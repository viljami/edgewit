//! `terms` and `cardinality` of a keyword with many values, which are counted for a whole segment at a time.

use super::{Indices, buckets::index_of, json, rstest};
use serde_json::Value;

/// 600 documents: the first hundred have the tag `same`, the others one of their own.
fn tagged() -> Indices {
    index_of((0..600).map(|n| {
        let tag = if n < 100 {
            "same".to_owned()
        } else {
            format!("t{n}")
        };
        json!({"n": n, "tag": tag})
    }))
}

/// Few documents, few values of many documents, and most values. Inside a `filter` nothing is counted for the segment,
/// and the answer is the same.
#[rstest]
#[case::few_documents(101, 104, json!([["t101", 1], ["t102", 1]]), 1, 3)]
#[case::few_values(0, 101, json!([["same", 100], ["t100", 1]]), 0, 2)]
#[case::most_values(50, 600, json!([["same", 50], ["t100", 1]]), 499, 501)]
fn the_values_of_a_keyword(
    #[case] from: u64,
    #[case] to: u64,
    #[case] first: Value,
    #[case] others: u64,
    #[case] distinct: usize,
) {
    let range = json!({"range": {"n": {"gte": from, "lt": to}}});
    let asked = json!({
        "values": {"terms": {"field": "tag", "size": 2}},
        "count": {"cardinality": {"field": "tag"}},
        "rare": {"rare_terms": {"field": "tag"}},
        "more": {"significant_terms": {"field": "tag", "min_doc_count": 1, "percentage": {}, "size": 2}},
    });
    let indices = tagged();

    let inside = json!({"f": {"filter": range, "aggs": asked}});
    let inside = indices.aggregate("visits", &inside).unwrap();
    let found = indices.aggregate_of("visits", &range, &asked).unwrap();

    let row = |bucket: &Value| json!([bucket["key"], bucket["doc_count"]]);
    let buckets = found["values"]["buckets"].as_array().unwrap();
    assert_eq!(buckets.iter().map(row).collect::<Value>(), first);
    assert_eq!(found["values"]["sum_other_doc_count"], others);
    assert_eq!(found["count"], json!({"value": distinct}));
    let rare = found["rare"]["buckets"].as_array().unwrap();
    assert_eq!(rare.len(), distinct - usize::from(from < 100));
    let more = found["more"]["buckets"].as_array().unwrap();
    assert_eq!(more.len(), 2);
    for (name, shown) in found.as_object().unwrap() {
        assert_eq!(&inside["f"][name], shown);
    }
}

/// A document has each value once, and one without values has the `missing` one.
#[test]
fn documents_with_several_values_and_with_none() {
    let tags = |n: i32| match n {
        0..40 => json!({"tag": ["also", format!("t{n}"), "also"]}),
        _ => json!({"n": n}),
    };
    let indices = index_of((0..45).map(tags));
    let first = json!({"field": "tag", "size": 2, "missing": "none"});
    let asked = json!({
        "values": {"terms": first},
        "count": {"cardinality": {"field": "tag"}},
        "all": {"cardinality": {"field": "tag", "missing": "none"}},
    });

    let found = indices.aggregate("visits", &asked).unwrap();

    let expected = json!([{"key": "also", "doc_count": 40}, {"key": "none", "doc_count": 5}]);
    assert_eq!(found["values"]["buckets"], expected);
    assert_eq!(found["count"], json!({"value": 41}));
    assert_eq!(found["all"], json!({"value": 42}));
}

/// Documents without a value among those with one each.
#[test]
fn documents_without_a_value_are_not_counted() {
    let indices = index_of((0..40).map(|n| {
        if n % 2 == 0 {
            json!({"tag": "even"})
        } else {
            json!({"n": n})
        }
    }));
    let asked =
        json!({"values": {"terms": {"field": "tag"}}, "count": {"cardinality": {"field": "tag"}}});

    let found = indices.aggregate("visits", &asked).unwrap();

    assert_eq!(
        found["values"]["buckets"],
        json!([{"key": "even", "doc_count": 20}])
    );
    assert_eq!(found["count"], json!({"value": 1}));
}
