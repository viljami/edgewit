//! Custom analyzers where Edgewit has an answer of its own: what it refuses, and what a restart keeps.

use reqwest::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    node::Node,
    rejection::{refused_create, refused_create_root_cause},
};

/// Each definition OpenSearch takes and Edgewit does not is refused by name, never accepted and ignored.
#[rstest]
#[case::filter(
    json!({"filter": {"f": {"type": "hunspell", "locale": "en_US"}}}),
    "filter [hunspell] is not supported by Edgewit: see the compatibility page"
)]
#[case::tokenizer(
    json!({"tokenizer": {"t": {"type": "uax_url_email"}}}),
    "tokenizer [uax_url_email] is not supported by Edgewit: see the compatibility page"
)]
#[case::analyzer(
    json!({"analyzer": {"a": {"type": "snowball"}}}),
    "analyzer [snowball] is not supported by Edgewit: see the compatibility page"
)]
#[case::file(
    json!({"filter": {"f": {"type": "stop", "stopwords_path": "stop.txt"}}}),
    "[stopwords_path] is not supported by Edgewit: see the compatibility page"
)]
#[case::synonyms_in_a_file(
    json!({"filter": {"f": {"type": "synonym_graph", "synonyms_path": "synonyms.txt"}}}),
    "[synonyms_path] is not supported by Edgewit: see the compatibility page"
)]
#[case::synonyms_in_a_set_and_here(
    json!({"filter": {"f": {"type": "synonym", "synonyms": ["a, b"], "synonyms_set": "s"}}}),
    "a synonym filter has either [synonyms] or [synonyms_set], not both"
)]
#[case::synonyms_set_for_indexing(
    json!({"filter": {"f": {"type": "synonym", "synonyms_set": "s", "updateable": false}}}),
    "[updateable] of a filter with [synonyms_set] cannot be [false]: the rules can change at any time"
)]
#[case::synonyms_set_that_does_not_exist(
    json!({"filter": {"f": {"type": "synonym", "synonyms_set": "no-such-set"}}}),
    "the synonyms set [no-such-set] does not exist: create it first with PUT /_synonyms/no-such-set"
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

#[tokio::test]
async fn a_field_with_a_gap_below_0_is_refused() {
    let field = json!({"type": "text", "position_increment_gap": -5});
    let body = json!({"mappings": {"properties": {"t": field}}}).to_string();

    let refusal = refused_create_root_cause("analysis-refused", &body).await;

    assert_eq!(refusal.error_type, "mapper_parsing_exception");
    assert_eq!(
        refusal.reason,
        "[position_increment_gap] on field [t] must be 0 or more in Edgewit, got [-5]"
    );
}

/// Analyzers, and an `ngram` tokenizer and a `shingle` filter wider than the index allows now.
#[tokio::test]
async fn analyzers_survive_a_restart() {
    let mut node = Node::start("analysis-restart").await;
    let body = json!({
        "settings": {
            "number_of_replicas": 0, "max_ngram_diff": 4, "max_shingle_diff": 6,
            "analysis": {
                "tokenizer": {"parts": {"type": "ngram", "min_gram": 2, "max_gram": 5}},
                "filter": {
                    "pairs": {"type": "shingle", "max_shingle_size": 6},
                    "cities": {"type": "synonym_graph", "synonyms": ["ny, new york"]},
                },
                "analyzer": {
                    "pairs": {"tokenizer": "standard", "filter": ["pairs"]},
                    "cities": {"tokenizer": "standard", "filter": ["cities"]},
                    "parts": {"tokenizer": "parts", "filter": ["lowercase"]},
                    "page": {"tokenizer": "standard", "char_filter": ["html_strip"], "filter": ["porter_stem"]},
                },
            },
        },
        "mappings": {"properties": {
            "code": {"type": "text", "analyzer": "parts", "search_analyzer": "whitespace"},
            "page": {"type": "text", "analyzer": "page", "search_quote_analyzer": "standard", "position_increment_gap": 2},
            "pairs": {"type": "text", "analyzer": "pairs", "search_analyzer": "keyword"},
            "city": {"type": "text", "search_analyzer": "cities"},
        }},
    });
    node.ok(Method::PUT, "/a", Some(&body)).await;
    let limit = json!({"index.max_ngram_diff": 1, "index.max_shingle_diff": 1});
    node.ok(Method::PUT, "/a/_settings", Some(&limit)).await;
    let document = json!({"code": "ABCDEF", "page": "<b>jumping</b>", "pairs": "a b c d e f", "city": "in ny"});
    index(&node, "1", &document).await;
    let before = node.ok(Method::GET, "/a", None).await;

    node.restart(true).await;

    assert_eq!(node.ok(Method::GET, "/a", None).await, before);
    index(&node, "2", &document).await;
    for query in [
        json!({"code": "bcde"}),
        json!({"page": "jumps"}),
        json!({"pairs": "a b c d e f"}),
        json!({"city": "new york"}),
    ] {
        let search = json!({"query": {"match": query}});
        let found = node.ok(Method::POST, "/a/_search", Some(&search)).await;
        assert_eq!(found["hits"]["total"]["value"], 2, "{search}");
    }
}
