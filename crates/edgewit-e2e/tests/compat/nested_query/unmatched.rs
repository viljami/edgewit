//! `nested` queries without a document whose objects may match.

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use super::{lines, nested};

/// Two conditions that no document can meet leave no objects to look for words in.
#[tokio::test]
async fn nested_queries_that_no_document_can_match() {
    let words = |clause: Value| {
        let both = json!({"bool": {"filter": [clause, {"term": {"items.p": 1}}]}});
        nested("items", both)
    };
    let deeper = |clause: Value| {
        let parts = nested("items.parts", json!({"bool": {"filter": [clause]}}));
        nested(
            "items",
            json!({"bool": {"must": [{"term": {"items.k": "none"}}, parts]}}),
        )
    };
    let queries = vec![
        words(json!({"terms": {"items.k": ["x", "y"]}})),
        words(json!({"terms": {"items.p": [77, 78]}})),
        words(json!({"prefix": {"items.k": "x"}})),
        words(json!({"wildcard": {"items.k": "x*y"}})),
        words(json!({"ids": {"values": ["none"]}})),
        deeper(json!({"terms": {"items.parts.u": ["q", "w"]}})),
        deeper(json!({"prefix": {"items.parts.u": "q"}})),
        json!({"bool": {"must_not": [words(json!({"terms": {"items.k": ["x", "y"]}}))]}}),
    ];
    assert_json_snapshot!(lines("nested-none", queries).await);
}
