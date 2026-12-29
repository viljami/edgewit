//! Regular expressions: the `regexp` query and `/regex/` in `query_string`, with Lucene's syntax, on the documents of
//! `full_text`.
//! <https://docs.opensearch.org/3.10/query-dsl/term/regexp/>
//! <https://docs.opensearch.org/3.10/query-dsl/regex-syntax/>

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::json;

use crate::{
    call::{created, ok, refused},
    full_text::{search_each, searchable},
    index::{delete_index_quietly, put_index, unique_name},
};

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

#[rstest]
#[case::negative("regexp", -1, "cannot be negative but was [-1]")]
#[case::past_the_ceiling("regexp", 1_000_001, "cannot exceed [1000000] but was [1000001]")]
#[case::negative_in_a_text("query_string", -1, "cannot be negative but was [-1]")]
#[case::past_the_ceiling_in_a_text(
    "query_string",
    1_000_001,
    "cannot exceed [1000000] but was [1000001]"
)]
#[tokio::test]
async fn an_automaton_has_at_most_a_million_states(
    #[case] query: &str,
    #[case] states: i64,
    #[case] why: &str,
) {
    let limited = limited(query, "a", states);
    let refusal = refused("POST", "/_search", Some(&limited)).await;
    let why = format!("[{query}] max_determinized_states {why}");
    assert_eq!(refusal, (400, "illegal_argument_exception".to_owned(), why));
}

/// A search for the regular expression `pattern` in `k`, of at most `states`.
fn limited(query: &str, pattern: &str, states: i64) -> String {
    let query = if query == "regexp" {
        json!({"regexp": {"k": {"value": pattern, "max_determinized_states": states}}})
    } else {
        json!({"query_string": {"query": format!("k:/{pattern}/"), "max_determinized_states": states}})
    };
    json!({"query": query}).to_string()
}

#[rstest]
#[tokio::test]
async fn a_query_may_ask_for_more_states(#[values("regexp", "query_string")] query: &str) {
    let name = unique_name("regexp-states");
    let mappings = json!({"mappings": {"properties": {"k": {"type": "keyword"}}}});
    put_index(&name, Some(&mappings)).await;
    let path = format!("/{name}/_doc/1?refresh=true");
    created("PUT", &path, r#"{"k":"aaa"}"#).await;

    let mut found = Vec::new();
    for pattern in ["a{20000}", "aaa|a{20000}"] {
        let body = limited(query, pattern, 100_000);
        let answer = ok("POST", &format!("/{name}/_search"), Some(&body)).await;
        found.push(answer["hits"]["total"]["value"].clone());
    }

    delete_index_quietly(&name).await;
    assert_eq!(found, [0, 1]);
}
