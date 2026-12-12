//! Full-text search (M8): `match_phrase`, exact and with `slop`, scored with BM25 on the documents of `full_text`.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/match-phrase/>

use insta::assert_json_snapshot;
use serde_json::json;

use crate::full_text::{search_each, searchable};

#[tokio::test]
async fn match_phrase_finds_terms_in_order() {
    let mut t = searchable("text-phrase").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"match_phrase": {"body": "quick brown fox"}}}),
            json!({"query": {"match_phrase": {"body": "lazy dog"}}}),
            json!({"query": {"match_phrase": {"body": "dog lazy"}}}),
            json!({"query": {"match_phrase": {"body": {"query": "dog lazy", "slop": 2}}}}),
            json!({"query": {"match_phrase": {"body": {"query": "the dog", "slop": 3}}}}),
            json!({"query": {"match_phrase": {"body": "fox fox"}}}),
            json!({"query": {"match_phrase": {"body": {"query": "fox fox", "slop": 4, "boost": 2}}}}),
            json!({"query": {"match_phrase": {"body": {"query": "first second", "slop": 150}}}}),
            json!({"query": {"match_phrase": {"body": {"query": "value second", "slop": 50}}}}),
            json!({"query": {"match_phrase": {"notes": "fox the dog"}}}),
            json!({"query": {"match_phrase": {"notes": "fox dog"}}}),
            json!({"query": {"match_phrase": {"notes": {"query": "the and", "zero_terms_query": "all"}}}}),
            json!({"query": {"match_phrase": {"body": "fox"}}}),
            json!({"query": {"match_phrase": {"title.raw": "Foxes"}}}),
            json!({"query": {"match_phrase": {"k": "a"}}}),
            json!({"query": {"match_phrase": {"code": {"query": "fn main", "analyzer": "whitespace"}}}}),
            json!({"query": {"bool": {"should": [{"match_phrase": {"body": "lazy dog"}}, {"match": {"body": "dog fox"}}]}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn match_phrase_refuses_bad_parameters() {
    let mut t = searchable("text-phrase-errors").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"match_phrase": {"body": {"query": "fox", "slop": -1}}}}),
            json!({"query": {"match_phrase": {"body": {"query": "fox", "slop": "abc"}}}}),
            json!({"query": {"match_phrase": {"body": {"query": "fox", "slop": null}}}}),
            json!({"query": {"match_phrase": {"body": {"query": "fox", "operator": "and"}}}}),
            json!({"query": {"match_phrase": {"body": {"slop": 1}}}}),
            json!({"query": {"match_phrase": {"body": {"query": "fox", "analyzer": "nope"}}}}),
            json!({"query": {"match_phrase": {"body": "fox", "title": "fox"}}}),
            json!({"query": {"match": {"body": {"query": "fox", "boost": null}}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}
