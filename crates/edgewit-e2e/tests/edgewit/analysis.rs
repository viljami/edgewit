//! Custom analyzers where Edgewit has an answer of its own: what it refuses, and what a restart keeps.

use reqwest::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use crate::{node::Node, rejection::refused_create};

/// Each definition OpenSearch takes and Edgewit does not is refused by name, never accepted and ignored.
#[rstest]
#[case::filter(
    json!({"filter": {"f": {"type": "synonym", "synonyms": ["a, b"]}}}),
    "filter [synonym] is not supported by Edgewit: see the compatibility page"
)]
#[case::tokenizer(
    json!({"tokenizer": {"t": {"type": "uax_url_email"}}}),
    "tokenizer [uax_url_email] is not supported by Edgewit: see the compatibility page"
)]
#[case::analyzer(
    json!({"analyzer": {"a": {"type": "thai"}}}),
    "analyzer [thai] is not supported by Edgewit: see the compatibility page"
)]
#[case::file(
    json!({"filter": {"f": {"type": "stop", "stopwords_path": "stop.txt"}}}),
    "[stopwords_path] is not supported by Edgewit: see the compatibility page"
)]
#[case::normalizer(
    json!({"normalizer": {"n": {"type": "custom", "filter": ["lowercase"]}}}),
    "the normalizer [n] is not supported by Edgewit: Edgewit has no normalizers"
)]
#[case::gap_below_0(
    json!({"analyzer": {"a": {"tokenizer": "standard", "position_increment_gap": -1}}}),
    "[position_increment_gap] of [a] must be 0 or more in Edgewit, got [-1]"
)]
#[tokio::test]
async fn definitions_that_edgewit_refuses(#[case] analysis: Value, #[case] reason: &str) {
    let body = json!({"settings": {"analysis": analysis}}).to_string();

    let refusal = refused_create("analysis-refused", &body).await;

    assert_eq!(refusal.error_type, "illegal_argument_exception");
    assert_eq!(refusal.reason, reason);
}

async fn index(node: &Node, id: &str, document: &Value) {
    let path = format!("/a/_doc/{id}?refresh=true");
    let (status, answer) = node.send(Method::PUT, &path, Some(document)).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
}

/// Analyzers, and an `ngram` tokenizer wider than the present `index.max_ngram_diff`.
#[tokio::test]
async fn analyzers_survive_a_restart() {
    let mut node = Node::start("analysis-restart").await;
    let body = json!({
        "settings": {
            "number_of_replicas": 0, "max_ngram_diff": 4,
            "analysis": {
                "tokenizer": {"parts": {"type": "ngram", "min_gram": 2, "max_gram": 5}},
                "analyzer": {
                    "parts": {"tokenizer": "parts", "filter": ["lowercase"]},
                    "page": {"tokenizer": "standard", "char_filter": ["html_strip"], "filter": ["porter_stem"]},
                },
            },
        },
        "mappings": {"properties": {
            "code": {"type": "text", "analyzer": "parts", "search_analyzer": "whitespace"},
            "page": {"type": "text", "analyzer": "page"},
        }},
    });
    node.ok(Method::PUT, "/a", Some(&body)).await;
    let limit = json!({"index.max_ngram_diff": 1});
    node.ok(Method::PUT, "/a/_settings", Some(&limit)).await;
    let document = json!({"code": "ABCDEF", "page": "<b>jumping</b>"});
    index(&node, "1", &document).await;
    let before = node.ok(Method::GET, "/a", None).await;

    node.restart(true).await;

    assert_eq!(node.ok(Method::GET, "/a", None).await, before);
    index(&node, "2", &document).await;
    for query in [json!({"code": "bcde"}), json!({"page": "jumps"})] {
        let search = json!({"query": {"match": query}});
        let found = node.ok(Method::POST, "/a/_search", Some(&search)).await;
        assert_eq!(found["hits"]["total"]["value"], 2, "{search}");
    }
}
