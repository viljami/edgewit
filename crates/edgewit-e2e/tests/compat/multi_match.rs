//! Full-text search (M8): `multi_match` over several fields, on the documents of `full_text`, and
//! `minimum_should_match` above the number of terms.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/multi-match/>

use insta::assert_json_snapshot;
use serde_json::json;

use crate::full_text::{search_each, searchable};

#[tokio::test]
async fn multi_match_combines_fields() {
    let mut t = searchable("text-multi").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"multi_match": {"query": "lazy fox", "fields": ["title", "body"]}}}),
            json!({"query": {"multi_match": {"query": "lazy fox", "fields": ["title^3", "body"], "tie_breaker": 0.3}}}),
            json!({"query": {"multi_match": {"query": "lazy fox", "fields": ["title", "body", "notes"], "type": "most_fields"}}}),
            json!({"query": {"multi_match": {"query": "dog", "fields": ["title", "body^0.5"], "type": "most_fields", "boost": 2}}}),
            json!({"query": {"multi_match": {"query": "quick brown", "fields": ["title", "body"], "type": "phrase"}}}),
            json!({"query": {"multi_match": {"query": "brown quick", "fields": ["title", "body"], "type": "phrase", "slop": 2}}}),
            json!({"query": {"multi_match": {"query": "fox", "fields": ["t*"]}}}),
            json!({"query": {"multi_match": {"query": "a"}}}),
            json!({"query": {"multi_match": {"query": "3", "fields": ["*"]}}}),
            json!({"query": {"multi_match": {"query": "fox dog", "fields": ["title", "body"], "operator": "and"}}}),
            json!({"query": {"multi_match": {"query": "the fox dog", "fields": ["body", "notes"], "minimum_should_match": "2"}}}),
            json!({"query": {"multi_match": {"query": "fox", "fields": ["body"]}}}),
            json!({"query": {"multi_match": {"query": "fox", "fields": ["nope"]}}}),
            json!({"query": {"bool": {"should": [{"multi_match": {"query": "fox dog", "fields": ["title", "body"], "type": "most_fields"}}, {"match": {"notes": "fox"}}]}}}),
            json!({"query": {"match": {"body": {"query": "fox dog", "minimum_should_match": 3}}}}),
            json!({"query": {"match": {"body": {"query": "fox dog", "operator": "and", "minimum_should_match": "1"}}}}),
            json!({"query": {"match": {"body": {"query": "fox", "minimum_should_match": 3}}}}),
            json!({"query": {"bool": {"should": [{"match": {"body": "fox"}}, {"match": {"title": "fox"}}], "minimum_should_match": 3}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn multi_match_refuses_bad_parameters() {
    let mut t = searchable("text-multi-errors").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"multi_match": {"fields": ["title"]}}}),
            json!({"query": {"multi_match": {"query": null, "fields": ["title"]}}}),
            json!({"query": {"multi_match": {"query": "fox", "type": "bogus"}}}),
            json!({"query": {"multi_match": {"query": "fox", "fields": ["title^abc"]}}}),
            json!({"query": {"multi_match": {"query": "fox", "tie_breaker": "x"}}}),
            json!({"query": {"multi_match": {"query": "fox", "operator": "xor"}}}),
            json!({"query": {"multi_match": {"query": "fox", "bogus": 1}}}),
            json!({"query": {"multi_match": {"query": "x", "fields": ["title", "n"]}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}
