//! Full-text search (M8): `prefix` and `wildcard` on `text` and `keyword` fields, on the documents of `full_text`.
//! <https://docs.opensearch.org/3.10/query-dsl/term/prefix/>
//! <https://docs.opensearch.org/3.10/query-dsl/term/wildcard/>

use insta::assert_json_snapshot;
use serde_json::json;

use crate::full_text::{search_each, searchable};

#[tokio::test]
async fn prefix_and_wildcard_match_terms() {
    let mut t = searchable("text-pattern").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"prefix": {"body": "do"}}}),
            json!({"query": {"prefix": {"body": "Do"}}}),
            json!({"query": {"prefix": {"body": {"value": "DO", "case_insensitive": true, "boost": 2}}}}),
            json!({"query": {"prefix": {"title.raw": "Lazy"}}}),
            json!({"query": {"prefix": {"k": ""}}}),
            json!({"query": {"prefix": {"tags": "Do"}}}),
            json!({"query": {"prefix": {"nope": "a"}}}),
            json!({"query": {"wildcard": {"body": "f?x*"}}}),
            json!({"query": {"wildcard": {"body": {"wildcard": "*AF*", "case_insensitive": true}}}}),
            json!({"query": {"wildcard": {"title.raw": "*o*"}}}),
            json!({"query": {"wildcard": {"code": {"value": "x_?", "rewrite": "constant_score"}}}}),
            json!({"query": {"wildcard": {"title": "café"}}}),
            json!({"query": {"bool": {"must": [{"prefix": {"body": "fox"}}], "should": [{"match": {"body": "dog"}}]}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn prefix_and_wildcard_refuse_bad_queries() {
    let mut t = searchable("text-pattern-errors").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"prefix": {"n": "1"}}}),
            json!({"query": {"wildcard": {"n": "1*"}}}),
            json!({"query": {"prefix": {"body": {"boost": 2}}}}),
            json!({"query": {"wildcard": {"body": {"value": "x", "bogus": 1}}}}),
            json!({"query": {"prefix": {"body": "x", "title": "y"}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}
