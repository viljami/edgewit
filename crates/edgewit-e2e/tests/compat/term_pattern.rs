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

/// `case_insensitive` ignores the case of `a` to `z` only, and every match scores the boost.
#[tokio::test]
async fn term_ignores_case_when_asked() {
    let mut t = searchable("term-any-case").await;
    let term = |field: &str, value: &str| json!({"query": {"term": {field: {"value": value, "case_insensitive": true}}}});
    search_each(
        &mut t,
        &[
            term("title.raw", "THE LAZY DOG"),
            term("body", "FOX"),
            term("body", "Fox jumps"),
            term("title", "CAFé"),
            term("title", "CAFÉ"),
            term("tags", "*"),
            term("nope", "x"),
            json!({"query": {"term": {"body": {"value": "FOX", "case_insensitive": true, "boost": 2}}}}),
            json!({"query": {"term": {"body": {"value": "FOX", "case_insensitive": "true"}}}}),
            json!({"query": {"term": {"body": {"value": "FOX", "case_insensitive": false}}}}),
            json!({"query": {"bool": {"must_not": [{"term": {"body": {"value": "FOX", "case_insensitive": true}}}]}}}),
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

/// Only the letters `a` to `z` are found in either case, but in a regular expression every letter is.
#[tokio::test]
async fn only_ascii_letters_ignore_case() {
    let mut t = searchable("ascii-any-case").await;
    let any_case = |kind: &str, value: &str| json!({"query": {kind: {"title": {"value": value, "case_insensitive": true}}}});
    search_each(
        &mut t,
        &[
            any_case("prefix", "CAFé"),
            any_case("prefix", "CAFÉ"),
            any_case("wildcard", "C?Fé"),
            any_case("wildcard", "*É"),
            any_case("regexp", "CAFÉ"),
            json!({"query": {"prefix": {"title": {"value": "CAF", "case_insensitive": "true"}}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn ignoring_case_is_refused_where_there_is_none() {
    let mut t = searchable("no-case").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"term": {"n": {"value": 1, "case_insensitive": true}}}}),
            json!({"query": {"term": {"n": {"value": 1, "case_insensitive": false}}}}),
            json!({"query": {"term": {"body": {"value": "fox", "case_insensitive": "yes"}}}}),
            json!({"query": {"prefix": {"body": {"value": "fox", "case_insensitive": "yes"}}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn a_phrase_prefix_needs_a_text_field() {
    let mut t = searchable("phrase-prefix-fields").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"match_phrase_prefix": {"tags": "do"}}}),
            json!({"query": {"match_phrase_prefix": {"title.raw": "The lazy"}}}),
            json!({"query": {"match_phrase_prefix": {"n": 1}}}),
            json!({"query": {"bool": {"must_not": [{"match_phrase_prefix": {"k": "a"}}]}}}),
            json!({"query": {"match_phrase_prefix": {"nope": "x"}}}),
            json!({"query": {"match_phrase_prefix": {"title": "the la"}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}
