use serde_json::json;

use super::{scoped, subs};

#[test]
fn scoped_keeps_the_query_without_conditions() {
    let query = json!({"match": {"title": "rust"}});
    assert_eq!(scoped(&json!({"query": query}), &[]), query);
    assert_eq!(scoped(&json!({}), &[]), json!({"match_all": {}}));
}

#[test]
fn scoped_filters_the_query_by_every_condition() {
    let query = json!({"match_all": {}});
    let conditions = [
        json!({"term": {"tag": {"value": "a"}}}),
        json!({"range": {"n": {"gte": 1.0}}}),
    ];
    assert_eq!(
        scoped(&json!({"query": query}), &conditions),
        json!({"bool": {"must": [{"match_all": {}}], "filter": conditions}})
    );
}

#[test]
fn subs_reads_either_spelling() {
    let short = json!({"aggs": {"a": {}}});
    let long = json!({"aggregations": {"b": {}}});
    assert!(subs(&short).contains_key("a"));
    assert!(subs(&long).contains_key("b"));
    assert!(subs(&json!({})).is_empty());
}
