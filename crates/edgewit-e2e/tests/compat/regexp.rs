//! Regular expressions: the `regexp` query and `/regex/` in `query_string`, with Lucene's syntax, on the documents of
//! `full_text`.
//! <https://docs.opensearch.org/3.10/query-dsl/term/regexp/>
//! <https://docs.opensearch.org/3.10/query-dsl/regex-syntax/>

use insta::assert_json_snapshot;
use serde_json::json;

use crate::full_text::{search_each, searchable};

#[tokio::test]
async fn regexp_matches_whole_terms() {
    let mut t = searchable("regexp").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"regexp": {"body": "fo.*"}}}),
            json!({"query": {"regexp": {"body": "Fo.*"}}}),
            json!({"query": {"regexp": {"body": {"value": "FOX(ES)?", "case_insensitive": true, "boost": 2}}}}),
            json!({"query": {"regexp": {"title.raw": "[A-Z][a-z]+ (bread|dogs)"}}}),
            json!({"query": {"regexp": {"body": "d[aeiou]g|la.y"}}}),
            json!({"query": {"regexp": {"body": "\\d+"}}}),
            json!({"query": {"regexp": {"body": {"value": "<2000-2100>", "flags": "INTERVAL"}}}}),
            json!({"query": {"regexp": {"body": {"value": "<2000-2100>", "flags": "NONE"}}}}),
            json!({"query": {"regexp": {"body": {"value": "@&.*x", "flags": "ALL"}}}}),
            json!({"query": {"regexp": {"body": {"value": "~(fox)", "flags": "COMPLEMENT", "rewrite": "constant_score"}}}}),
            json!({"query": {"regexp": {"body": {"value": "f\"ox\"", "flags_value": 255, "max_determinized_states": 10000}}}}),
            json!({"query": {"regexp": {"k": "[^a]"}}}),
            json!({"query": {"regexp": {"nope": "a.*"}}}),
            json!({"query": {"bool": {"must": [{"regexp": {"body": "fox.*"}}], "should": [{"match": {"body": "dog"}}]}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn regexp_refuses_bad_queries() {
    let mut t = searchable("regexp-errors").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"regexp": {"n": "1"}}}),
            json!({"query": {"regexp": {"body": "[a"}}}),
            json!({"query": {"regexp": {"body": "fox)"}}}),
            json!({"query": {"regexp": {"body": "x{2"}}}),
            json!({"query": {"regexp": {"body": "<abc>"}}}),
            json!({"query": {"regexp": {"body": {"value": "x", "flags": "BOGUS"}}}}),
            json!({"query": {"regexp": {"body": {"value": "x", "bogus": 1}}}}),
            json!({"query": {"regexp": {"body": "x", "title": "y"}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn query_string_reads_regular_expressions() {
    let mut t = searchable("regexp-query-string").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"query_string": {"query": "body:/fo.*/"}}}),
            json!({"query": {"query_string": {"query": "body:/FO[XY]/"}}}),
            json!({"query": {"query_string": {"query": "title.raw:/Lazy.*/"}}}),
            json!({"query": {"query_string": {"query": "title.raw:/lazy.*/"}}}),
            json!({"query": {"query_string": {"query": "body:/fo.*/^3 body:dog"}}}),
            json!({"query": {"query_string": {"query": "/do.*/", "fields": ["body"]}}}),
            json!({"query": {"query_string": {"query": "body:/(bread|butter) honey/ OR body:/hon.y/~2"}}}),
            json!({"query": {"query_string": {"query": "body:/fox/ AND NOT body:/dog/"}}}),
            json!({"query": {"query_string": {"query": "body:/[a/", "lenient": false}}}),
            json!({"query": {"query_string": {"query": "body:/fo"}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}
