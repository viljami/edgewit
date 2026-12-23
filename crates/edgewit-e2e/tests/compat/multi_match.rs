//! Full-text search (M8): `multi_match` over several fields, on the documents of `full_text`, and
//! `minimum_should_match` above the number of terms.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/multi-match/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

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

/// The last word of `phrase_prefix` and `bool_prefix` is the start of one.
#[tokio::test]
async fn multi_match_completes_the_last_word() {
    let mut t = searchable("text-multi-prefix").await;
    let both = json!(["title", "body"]);
    search_each(
        &mut t,
        &[
            json!({"query": {"multi_match": {"query": "quick bro", "fields": both, "type": "phrase_prefix"}}}),
            json!({"query": {"multi_match": {"query": "a f", "fields": ["title^2", "body", "notes"], "type": "phrase_prefix", "tie_breaker": 0.3}}}),
            json!({"query": {"multi_match": {"query": "fox br", "fields": both, "type": "phrase_prefix", "slop": 3}}}),
            json!({"query": {"multi_match": {"query": "the b", "fields": both, "type": "phrase_prefix", "max_expansions": 1}}}),
            json!({"query": {"multi_match": {"query": "fo", "fields": both, "type": "phrase_prefix"}}}),
            json!({"query": {"multi_match": {"query": "lazy d", "type": "phrase_prefix"}}}),
            json!({"query": {"multi_match": {"query": "lazy d", "fields": ["title", "k"], "type": "phrase_prefix", "lenient": true}}}),
            json!({"query": {"multi_match": {"query": "the", "fields": ["notes"], "type": "phrase_prefix", "zero_terms_query": "all"}}}),
            json!({"query": {"multi_match": {"query": "quick bro", "fields": both, "type": "bool_prefix"}}}),
            json!({"query": {"multi_match": {"query": "quick bro", "fields": ["title^2", "body"], "type": "bool_prefix", "operator": "and"}}}),
            json!({"query": {"multi_match": {"query": "lazy dog fo", "fields": both, "type": "bool_prefix", "minimum_should_match": 2, "tie_breaker": 0}}}),
            json!({"query": {"multi_match": {"query": "quack bro", "fields": both, "type": "bool_prefix", "fuzziness": 1}}}),
            json!({"query": {"multi_match": {"query": "lazy b", "fields": ["body", "k"], "type": "bool_prefix"}}}),
            json!({"query": {"bool": {"must": [{"multi_match": {"query": "quick bro", "fields": both, "type": "bool_prefix"}}], "should": [{"match": {"body": "honey"}}]}}}),
            json!({"query": {"match_phrase_prefix": {"body": "the f"}}}),
            json!({"query": {"match_phrase_prefix": {"body": {"query": "fox fo", "slop": 2}}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

/// `cross_fields` searches like fields as one: each word may be in any of them, weighed as if they were one field.
#[tokio::test]
async fn cross_fields_finds_each_word_in_any_field() {
    let mut t = searchable("text-multi-cross").await;
    let both = json!(["title", "body"]);
    search_each(
        &mut t,
        &[
            json!({"query": {"multi_match": {"query": "lazy fox", "fields": both, "type": "cross_fields"}}}),
            json!({"query": {"multi_match": {"query": "lazy fox", "fields": both, "operator": "and", "type": "cross_fields"}}}),
            json!({"query": {"multi_match": {"query": "quick brown dog", "fields": both, "minimum_should_match": 2, "type": "cross_fields"}}}),
            json!({"query": {"multi_match": {"query": "lazy fox", "fields": ["title^3", "body"], "tie_breaker": 0.3, "type": "cross_fields"}}}),
            json!({"query": {"multi_match": {"query": "lazy fox", "fields": both, "tie_breaker": 1, "type": "cross_fields"}}}),
            json!({"query": {"multi_match": {"query": "lazy fox", "fields": ["title", "body", "notes"], "type": "cross_fields"}}}),
            json!({"query": {"multi_match": {"query": "a fox", "fields": ["title", "body", "k"], "type": "cross_fields"}}}),
            json!({"query": {"multi_match": {"query": "a", "fields": ["k", "title"], "analyzer": "standard", "type": "cross_fields"}}}),
            json!({"query": {"multi_match": {"query": "the", "fields": both, "analyzer": "stop", "type": "cross_fields"}}}),
            json!({"query": {"multi_match": {"query": "the", "fields": both, "analyzer": "stop", "zero_terms_query": "all", "type": "cross_fields"}}}),
            json!({"query": {"multi_match": {"query": "fox", "fields": ["body"], "type": "cross_fields"}}}),
            json!({"query": {"multi_match": {"query": "fox 3", "type": "cross_fields"}}}),
            json!({"query": {"bool": {"must": [{"multi_match": {"query": "lazy fox", "fields": both, "type": "cross_fields"}}], "should": [{"match": {"body": "honey"}}]}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn multi_match_refuses_what_a_type_does_not_take() {
    let mut t = searchable("text-multi-types").await;
    let of = |kind: &str, name: &str, value: Value| json!({"query": {"multi_match": {"query": "fox", "fields": ["title"], "type": kind, name: value}}});
    search_each(
        &mut t,
        &[
            of("phrase_prefix", "fuzziness", json!(1)),
            of("phrase_prefix", "max_expansions", json!(0)),
            of("phrase_prefix", "fields", json!(["title", "k"])),
            of("bool_prefix", "slop", json!(1)),
            of("bool_prefix", "cutoff_frequency", json!(0.1)),
            of("cross_fields", "fuzziness", json!(1)),
            of("cross_fields", "analyzer", json!("nope")),
            of("cross_fields", "fields", json!(["title", "n"])),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

/// An `analyzer` splits the text for a `keyword` field too.
#[tokio::test]
async fn an_analyzer_splits_the_text_for_a_keyword() {
    let mut t = searchable("text-keyword-analyzer").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"match": {"k": {"query": "A b", "analyzer": "standard"}}}}),
            json!({"query": {"match": {"k": {"query": "A b", "analyzer": "standard", "operator": "and"}}}}),
            json!({"query": {"match": {"k": "A b"}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}
