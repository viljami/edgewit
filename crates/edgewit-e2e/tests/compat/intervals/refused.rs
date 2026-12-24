//! What `intervals` refuses.

use insta::assert_json_snapshot;
use serde_json::json;

use super::*;

#[tokio::test]
async fn refused_rules() {
    let rules = [
        json!({"match": {}}),
        json!({"match": "x"}),
        json!({"match": {"query": 1}}),
        json!({"match": {"query": null}}),
        json!({"match": {"query": "a", "bogus": 1}}),
        json!({"match": {"query": "a", "max_gaps": "x"}}),
        json!({"match": {"query": "a", "max_gaps": true}}),
        json!({"match": {"query": "a", "mode": "x"}}),
        json!({"match": {"query": "a", "ordered": "x"}}),
        json!({"match": {"query": "a", "ordered": 1}}),
        json!({"match": {"query": "a", "filter": {}}}),
        json!({"match": {"query": "a", "filter": []}}),
        json!({"match": {"query": "a", "filter": {"before": {}}}}),
        json!({"match": {"query": "a", "filter": {"before": 1}}}),
        json!({"match": {"query": "a", "filter": {"beside": text("b")}}}),
        json!({"match": {"query": "a", "filter": {"before": text("b"), "after": text("b")}}}),
        json!({"match": {"query": "a", "filter": {"before": {"match": {"query": "b"}, "prefix": {"prefix": "x"}}}}}),
        json!({"any_of": {}}),
        json!({"any_of": {"intervals": 1}}),
        json!({"any_of": {"intervals": [{}]}}),
        json!({"any_of": {"intervals": [{"bogus": {}}]}}),
        json!({"any_of": {"intervals": [], "max_gaps": 1}}),
        json!({"all_of": {}}),
        json!({"all_of": {"intervals": [text("a")], "max_gaps": null}}),
        json!({"all_of": {"intervals": [text("a")], "x": 1}}),
        json!({"prefix": {}}),
        json!({"prefix": {"prefix": "a", "x": 1}}),
        json!({"wildcard": {"pattern": 1}}),
        json!({"wildcard": {"pattern": "a", "x": 1}}),
        json!({"regexp": {"pattern": "a", "flags": "BOGUS"}}),
        json!({"regexp": {"pattern": "a", "x": 1}}),
        json!({"fuzzy": {"term": "a", "fuzziness": "x"}}),
        json!({"fuzzy": {"term": "a", "fuzziness": []}}),
        json!({"fuzzy": {"term": "a", "x": 1}}),
        json!({"bogus": {}}),
        json!({"match": {"query": "a"}, "any_of": {}}),
        json!({"boost": "x", "match": {"query": "a"}}),
        json!({"boost": 2}),
        json!({}),
        json!(1),
        json!([]),
    ];
    assert_json_snapshot!(compared(on_t(rules)).await);
}

#[tokio::test]
async fn refused_queries() {
    let queries = [
        json!({}),
        json!([]),
        json!(1),
        json!({"_name": "x"}),
        json!({"t": text("a"), "k": text("a")}),
    ];
    assert_json_snapshot!(compared(queries).await);
}
