//! The `dictionary_decompounder` and `cjk_bigram` token filters, as OpenSearch 3.10.1 has them.
//! <https://docs.opensearch.org/3.10/analyzers/token-filters/dictionary-decompounder/>
//! <https://docs.opensearch.org/3.10/analyzers/token-filters/cjk-bigram/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
};

/// `[tokenizer, filters, text, answer]`. Edgewit's own tests hold its filters against the same list.
const CASES: &str = include_str!("../../../edgewit-core/src/analysis/filter/tests/compounds.json");

/// `東京 0-2 @0 x2 <DOUBLE>` for a token from offset 0 to 2 at position 0 that spans two positions, or `! ` and the error.
fn answered(answer: &Value) -> String {
    let error = &answer["error"];
    if let Some(reason) = error["reason"].as_str() {
        return format!("! {}: {reason}", error["type"].as_str().unwrap());
    }
    let place = |token: &Value| {
        let text = |key: &str| token[key].as_str().unwrap().to_owned();
        let place = format!(
            "{} {}-{} @{}",
            text("token"),
            token["start_offset"],
            token["end_offset"],
            token["position"]
        );
        let length = token.get("positionLength");
        let length = length.map_or(String::new(), |length| format!(" x{length}"));
        format!("{place}{length} {}", text("type"))
    };
    let tokens: Vec<String> = answer["tokens"]
        .as_array()
        .unwrap()
        .iter()
        .map(place)
        .collect();
    tokens.join(" | ")
}

#[tokio::test]
async fn tokens_of_a_list() {
    let cases: Vec<(String, Value, String, String)> = serde_json::from_str(CASES).unwrap();
    for (tokenizer, filters, text, expected) in cases {
        let body = json!({"tokenizer": tokenizer, "filter": filters, "text": text}).to_string();
        let (_, answer) = call("POST", "/_analyze", Some(&body)).await;
        assert_eq!(answered(&answer), expected, "{filters} of {text}");
    }
}

/// With the characters a query is a graph of words: a pair, or its two characters after each other.
#[rstest]
#[case::a_part(json!({"match": {"compound": "schiff"}}), &["1", "2"])]
#[case::any_part_of_a_compound(json!({"match": {"compound": {"query": "donauschiff", "operator": "and"}}}), &["1", "2"])]
#[case::parts_as_words(json!({"match": {"compound": {"query": "donau schiff", "operator": "and"}}}), &["1"])]
#[case::a_phrase_of_parts(json!({"match_phrase": {"compound": "dampf fahrt"}}), &["1"])]
#[case::one_character(json!({"match": {"pairs": "京"}}), &["1", "2"])]
#[case::a_pair(json!({"match": {"pairs": {"query": "東京", "operator": "and"}}}), &["1", "2"])]
#[case::a_phrase_of_pairs(json!({"match_phrase": {"pairs": "東京都"}}), &["1"])]
#[tokio::test]
async fn searches(#[case] query: Value, #[case] expected: &[&str]) {
    let index = unique_name("compounds");
    let body = json!({
        "settings": {"analysis": {
            "filter": {
                "parts": {"type": "dictionary_decompounder", "word_list": ["donau", "dampf", "schiff"]},
                "pairs": {"type": "cjk_bigram", "output_unigrams": true},
            },
            "analyzer": {
                "compound": {"type": "custom", "tokenizer": "standard", "filter": ["lowercase", "parts"]},
                "pairs": {"type": "custom", "tokenizer": "standard", "filter": ["pairs"]},
            },
        }},
        "mappings": {"properties": {
            "compound": {"type": "text", "analyzer": "compound"},
            "pairs": {"type": "text", "analyzer": "pairs"},
        }},
    });
    ok("PUT", &format!("/{index}"), Some(&body.to_string())).await;
    for (id, compound, pairs) in [
        ("1", "Donaudampfschiff Fahrt", "東京都"),
        ("2", "Raumschiff Fahrt", "京東 東 京"),
        ("3", "Meer", "大阪"),
    ] {
        let source = json!({"compound": compound, "pairs": pairs}).to_string();
        let path = format!("/{index}/_doc/{id}?refresh=true");
        let (status, _) = call("PUT", &path, Some(&source)).await;
        assert_eq!(status, StatusCode::CREATED);
    }

    let search = json!({"query": query});
    let answer = ok(
        "POST",
        &format!("/{index}/_search"),
        Some(&search.to_string()),
    )
    .await;
    delete_index_quietly(&index).await;
    let hits = answer["hits"]["hits"].as_array().unwrap();
    let mut ids: Vec<&str> = hits
        .iter()
        .map(|hit| hit["_id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, expected);
}
