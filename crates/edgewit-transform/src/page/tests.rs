use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::{buckets, count, document, document_id, search};
use crate::definition::Definition;

fn transform(aggregations: &Value) -> Definition {
    let transform = json!({
        "schedule": {"interval": {"period": 1, "unit": "Minutes"}},
        "description": "", "source_index": "s", "target_index": "t", "page_size": 10,
        "groups": [
            {"terms": {"source_field": "k", "target_field": "key"}},
            {"terms": {"source_field": "d"}},
        ],
        "aggregations": aggregations,
    });
    Definition::parse(&json!({ "transform": transform }), 0).unwrap()
}

#[test]
fn a_search_asks_for_the_buckets_after_a_key() {
    let aggregations = json!({"s": {"sum": {"field": "n"}}});
    let transform = transform(&aggregations);
    let query = json!({"term": {"k": "a"}});
    let after = json!({"key": "a", "d": 1});
    let sources = json!([
        {"key": {"terms": {"field": "k", "missing_bucket": true}}},
        {"d": {"terms": {"field": "d", "missing_bucket": true}}},
    ]);
    assert_eq!(
        search(&transform, &query, 7, Some(&after), true),
        json!({
            "size": 0, "timeout": "5m", "track_total_hits": false, "query": query,
            "aggregations": {"transform": {
                "composite": {"size": 7, "sources": sources, "after": after},
                "aggregations": {"=s": {"sum": {"field": "n"}}},
            }},
        })
    );
    let plain = search(&transform, &query, 7, None, false);
    assert_eq!(
        plain["aggregations"],
        json!({"transform": {"composite": {"size": 7, "sources": sources}}})
    );
}

#[test]
fn an_answer_has_buckets_until_the_last_page() {
    let mut answer = json!({"aggregations": {"transform": {
        "after_key": {"key": "a"}, "buckets": [{"doc_count": 3}]
    }}});
    let (found, after) = buckets(&mut answer);
    assert_eq!(found.iter().map(count).collect::<Vec<_>>(), [3]);
    assert_eq!(after, Some(json!({"key": "a"})));
    let mut last = json!({"aggregations": {"transform": {"buckets": []}}});
    assert_eq!(buckets(&mut last), (Vec::new(), None));
}

/// The document that OpenSearch 3.10.1 makes of such a bucket.
#[test]
fn a_bucket_becomes_a_document() {
    let aggregations = json!({
        "s": {"sum": {"field": "n"}},
        "at": {"avg": {"field": "d"}},
        "p": {"percentiles": {"field": "n"}},
        "listed": {"percentiles": {"field": "n", "keyed": false}},
        "none": {"max": {"field": "n"}},
        "c": {"value_count": {"field": "n"}},
        "doc_count": {"sum": {"field": "n"}},
        "own": {"scripted_metric": {"map_script": "", "combine_script": "", "reduce_script": ""}},
    });
    let transform = transform(&aggregations);
    let bucket = json!({
        "key": {"key": null, "d": 5}, "doc_count": 2,
        "=s": {"value": 3.0},
        "=at": {"value": 7.9, "value_as_string": "1970-01-01T00:00:00.007Z"},
        "=p": {"values": {"50.0": 1.5, "50.0_as_string": "1.5"}},
        "=listed": {"values": [{"key": 50.0, "value": 1.5}]},
        "=none": {"value": null},
        "=c": {"value": 2},
        "=doc_count": {"value": 9.0},
        "=own": {"value": {"values": [1, "x"]}},
    });
    let dates = BTreeSet::from(["at".to_owned(), "d".to_owned()]);
    let expected = json!({
        "transform._id": "x", "_doc_count": 2, "transform._doc_count": 2, "key": null, "d": 5,
        "s": 3.0, "at": 7, "p": {"50.0": 1.5}, "listed": {"50.0": 1.5}, "none": null,
        "c": 2.0, "doc_count": 9.0, "own": {"values": [1, "x"]},
    });
    assert_eq!(document(&transform, &bucket, &dates, Some("x")), expected);
    let previewed = document(&transform, &bucket, &dates, None);
    assert_eq!(previewed.get("transform._id"), None);
}

#[test]
fn a_bucket_always_has_the_same_document() {
    let transform = transform(&json!({}));
    let id = |id: &str, key: Value| document_id(&transform, id, &json!({ "key": key }));
    let one = id("x", json!({"key": "a", "d": 1}));
    assert_eq!(one.len(), 22);
    assert_eq!(one, id("x", json!({"d": 1, "key": "a"})));
    assert_ne!(one, id("y", json!({"key": "a", "d": 1})));
    assert_ne!(one, id("x", json!({"key": "a", "d": 2})));
    assert_ne!(one, id("x", json!({"key": null, "d": 1})));
}
