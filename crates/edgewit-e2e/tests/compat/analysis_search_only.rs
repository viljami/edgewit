//! Synonym filters with `updateable: true`, which only searches can use.
//! <https://docs.opensearch.org/3.10/analyzers/token-filters/synonym/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{call::call, index::unique_name};

const IN_A_FIELD: &str =
    "analyzer [my] contains filters [syn] that are not allowed to run in index time mode.";

/// The settings and mappings of an index with these analyzers, whose filters are updateable.
fn body(analyzers: &Value, field: &Value) -> String {
    json!({
        "settings": {
            "number_of_replicas": 0,
            "analysis": {
                "filter": {
                    "syn": {"type": "synonym", "synonyms": ["laptop, notebook"], "updateable": true},
                    "graph": {"type": "synonym_graph", "synonyms": ["tv, television set"], "updateable": "true"},
                    "fixed": {"type": "synonym", "synonyms": ["pc, computer"], "updateable": false},
                    "both": {"type": "multiplexer", "filters": ["lowercase", "syn"]},
                },
                "analyzer": analyzers,
            },
        },
        "mappings": {"properties": {"t": field}},
    })
    .to_string()
}

fn mapper(reason: &str) -> Value {
    json!({"type": "mapper_exception", "reason": reason})
}

#[rstest]
#[case::alone(json!(["syn"]), json!({"type": "text", "analyzer": "my"}), "[syn]")]
#[case::beside_a_search_analyzer(json!(["syn"]), json!({"type": "text", "analyzer": "my", "search_analyzer": "standard"}), "[syn]")]
#[case::two_of_three(json!(["fixed", "syn", "lowercase", "graph"]), json!({"type": "text", "analyzer": "my"}), "[syn, graph]")]
#[case::in_a_multiplexer(json!(["both"]), json!({"type": "text", "analyzer": "my"}), "[both]")]
#[case::in_a_multi_field(json!(["syn"]), json!({"type": "text", "fields": {"words": {"type": "text", "analyzer": "my"}}}), "[syn]")]
#[tokio::test]
async fn a_field_is_not_indexed_with_them(
    #[case] filters: Value,
    #[case] field: Value,
    #[case] refused: &str,
) {
    let analyzers = json!({"my": {"tokenizer": "standard", "filter": filters}});
    let path = format!("/{}", unique_name("search-only"));

    let (status, answer) = call("PUT", &path, Some(&body(&analyzers, &field))).await;

    let reason = format!(
        "analyzer [my] contains filters {refused} that are not allowed to run in index time mode."
    );
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        answer["error"],
        json!({
            "root_cause": [mapper(&reason)],
            "type": "mapper_parsing_exception",
            "reason": format!("Failed to parse mapping [_doc]: {reason}"),
            "caused_by": mapper(&reason),
        })
    );
}

#[tokio::test]
async fn the_default_analyzer_has_none() {
    let analyzers = json!({"default": {"tokenizer": "standard", "filter": ["syn"]}});
    let path = format!("/{}", unique_name("search-only"));

    let (status, answer) = call(
        "PUT",
        &path,
        Some(&body(&analyzers, &json!({"type": "text"}))),
    )
    .await;

    let reason =
        "analyzer [default] contains filters [syn] that are not allowed to run in all mode.";
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        answer["error"],
        json!({
            "root_cause": [mapper(reason)],
            "type": "mapper_exception",
            "reason": reason,
        })
    );
}

#[tokio::test]
async fn a_new_field_is_not_indexed_with_them() {
    let analyzers = json!({"my": {"tokenizer": "standard", "filter": ["syn"]}});
    let path = format!("/{}", unique_name("search-only"));
    let (status, answer) = call(
        "PUT",
        &path,
        Some(&body(&analyzers, &json!({"type": "text"}))),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    let field = json!({"properties": {"new": {"type": "text", "analyzer": "my"}}}).to_string();
    let (status, answer) = call("PUT", &format!("{path}/_mapping"), Some(&field)).await;

    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        answer["error"],
        json!({
            "root_cause": [mapper(IN_A_FIELD)],
            "type": "mapper_exception",
            "reason": IN_A_FIELD,
        })
    );
}

#[rstest]
#[case::search_analyzer(json!({"my": {"tokenizer": "standard", "filter": ["syn"]}}), json!({"type": "text", "search_analyzer": "my", "analyzer": "standard"}), json!({"match": {"t": "laptop"}}))]
#[case::search_quote_analyzer(json!({"my": {"tokenizer": "standard", "filter": ["syn"]}}), json!({"type": "text", "search_quote_analyzer": "my"}), json!({"match_phrase": {"t": "a laptop"}}))]
#[case::default_search(json!({"default_search": {"tokenizer": "standard", "filter": ["syn"]}}), json!({"type": "text"}), json!({"match": {"t": "laptop"}}))]
#[case::named_by_the_query(json!({"my": {"tokenizer": "standard", "filter": ["syn"]}}), json!({"type": "text"}), json!({"match": {"t": {"query": "laptop", "analyzer": "my"}}}))]
#[tokio::test]
async fn searches_use_them(#[case] analyzers: Value, #[case] field: Value, #[case] query: Value) {
    let path = format!("/{}", unique_name("search-only"));
    let (status, answer) = call("PUT", &path, Some(&body(&analyzers, &field))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let document = format!("{path}/_doc/1?refresh=true");
    let (status, answer) = call("PUT", &document, Some(r#"{"t": "a notebook"}"#)).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");

    let count = format!("{path}/_count");
    let (_, found) = call("POST", &count, Some(&json!({"query": query}).to_string())).await;
    let other = json!({"query": {"match": {"t": "tv"}}}).to_string();
    let (_, none) = call("POST", &count, Some(&other)).await;

    assert_eq!((&found["count"], &none["count"]), (&json!(1), &json!(0)));
}
