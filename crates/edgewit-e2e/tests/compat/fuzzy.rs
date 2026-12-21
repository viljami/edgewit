//! Fuzzy terms: the `fuzzy` query and `term~` in `query_string`, scored as Lucene's default blended rewrite scores
//! them, on the documents of `full_text`.
//! <https://docs.opensearch.org/3.10/query-dsl/term/fuzzy/>
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/query-string/>

use insta::assert_json_snapshot;
use serde_json::json;

use crate::full_text::{search_each, searchable};

#[tokio::test]
async fn fuzzy_matches_terms_within_its_edits() {
    let mut t = searchable("fuzzy").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"fuzzy": {"body": "fox"}}}),
            json!({"query": {"fuzzy": {"body": {"value": "foxs", "fuzziness": 2}}}}),
            json!({"query": {"fuzzy": {"body": {"value": "laxy", "fuzziness": "1.5", "boost": 2}}}}),
            json!({"query": {"fuzzy": {"body": {"value": "dgo", "fuzziness": "AUTO:2,4"}}}}),
            json!({"query": {"fuzzy": {"body": {"value": "dgo", "transpositions": false}}}}),
            json!({"query": {"fuzzy": {"body": {"value": "bown", "prefix_length": 1}}}}),
            json!({"query": {"fuzzy": {"body": {"value": "foxs", "fuzziness": 2, "max_expansions": 1}}}}),
            json!({"query": {"fuzzy": {"body": {"value": "foxs", "fuzziness": 2, "rewrite": "constant_score"}}}}),
            json!({"query": {"fuzzy": {"body": {"value": "foxs", "rewrite": "top_terms_blended_freqs_1"}}}}),
            json!({"query": {"fuzzy": {"title.raw": "Foxez"}}}),
            json!({"query": {"fuzzy": {"k": {"value": "b", "fuzziness": 1}}}}),
            json!({"query": {"fuzzy": {"body": "FOX"}}}),
            json!({"query": {"fuzzy": {"nope": "fox"}}}),
            json!({"query": {"bool": {"must": [{"fuzzy": {"body": "dgo"}}], "should": [{"match": {"body": "lazy"}}]}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn fuzzy_refuses_bad_queries() {
    let mut t = searchable("fuzzy-errors").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"fuzzy": {"n": "1"}}}),
            json!({"query": {"fuzzy": {"body": {"value": "fox", "fuzziness": "bogus"}}}}),
            json!({"query": {"fuzzy": {"body": {"value": "fox", "max_expansions": 0}}}}),
            json!({"query": {"fuzzy": {"body": {"value": "fox", "prefix_length": -1}}}}),
            json!({"query": {"fuzzy": {"body": {"value": "fox", "bogus": 1}}}}),
            json!({"query": {"fuzzy": {"body": {"value": null}}}}),
            json!({"query": {"fuzzy": {"body": "x", "title": "y"}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn query_string_reads_fuzzy_terms() {
    let mut t = searchable("fuzzy-query-string").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"query_string": {"query": "body:fox~"}}}),
            json!({"query": {"query_string": {"query": "body:Foxs~2"}}}),
            json!({"query": {"query_string": {"query": "body:foxs~1.5^2 body:dog"}}}),
            json!({"query": {"query_string": {"query": "body:laxy^3~1"}}}),
            json!({"query": {"query_string": {"query": "body:foxs~0.5"}}}),
            json!({"query": {"query_string": {"query": "body:fo~"}}}),
            json!({"query": {"query_string": {"query": "body:fo*~"}}}),
            json!({"query": {"query_string": {"query": "foxs~", "fields": ["body^2", "title.raw", "n"]}}}),
            json!({"query": {"query_string": {"query": "dgo~", "default_field": "body", "fuzziness": 0}}}),
            json!({"query": {"query_string": {"query": "body:foxs~2", "fuzzy_max_expansions": 1}}}),
            json!({"query": {"query_string": {"query": "body:dgo~", "fuzzy_transpositions": false}}}),
            json!({"query": {"query_string": {"query": "body:foxs~2", "fuzzy_rewrite": "constant_score"}}}),
            json!({"query": {"query_string": {"query": "n:5~"}}}),
            json!({"query": {"query_string": {"query": "n:5~", "lenient": false}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}
