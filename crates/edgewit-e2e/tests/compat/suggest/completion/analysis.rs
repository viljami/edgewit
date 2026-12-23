//! How the texts of a `completion` field and of its searches are split into words.

use serde_json::{Value, json};

use super::{index, starting, suggested};
use crate::index::delete_index_quietly;

fn docs() -> Vec<Value> {
    vec![
        json!({"s": "The Rolling Stones"}),
        json!({"s": "Rolling Stones"}),
        json!({"s": "Queens of the stone age"}),
        json!({"s": "New York Dolls"}),
        json!({"s": "NY dolls"}),
        json!({"s": "straße 7"}),
    ]
}

/// What searches for these prefixes find when the field `s` has the parameters `field`.
async fn found(field: Value, prefixes: &[&str]) -> Value {
    let mut mapping = json!({"type": "completion"});
    for (name, value) in field.as_object().unwrap() {
        mapping[name] = value.clone();
    }
    let index = index(1, json!({"s": mapping}), &docs()).await;
    let suggestions = prefixes
        .iter()
        .map(|text| (*text, starting(text, &json!({}))));
    let shown = suggested(&index, suggestions.collect()).await;
    delete_index_quietly(&index).await;
    shown
}

#[tokio::test]
async fn words_are_kept_apart_or_not() {
    let prefixes = ["rollings", "rolling s", "therolling", "straße", "strasse"];
    let shown = json!({
        "apart": found(json!({}), &prefixes).await,
        "together": found(json!({"preserve_separators": false}), &prefixes).await,
    });
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn stop_words_leave_a_gap_or_not() {
    let prefixes = [
        "rolling",
        "the rolling",
        "queens stone",
        "queens of the stone",
        "queens of",
        "queens the ",
        "the",
    ];
    let shown = json!({
        "a gap": found(json!({"analyzer": "no_the"}), &prefixes).await,
        "no gap": found(
            json!({"analyzer": "no_the", "preserve_position_increments": false}),
            &prefixes,
        ).await,
    });
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn other_analyzers() {
    let shown = json!({
        "synonyms": found(json!({"analyzer": "same"}), &["ny d", "new york d", "new d"]).await,
        "synonyms of the search": found(
            json!({"search_analyzer": "same"}),
            &["ny d", "new york d", "fast"],
        ).await,
        "whole texts": found(json!({"analyzer": "keyword"}), &["Rolling S", "rolling", "straße 7"]).await,
        "standard": found(json!({"analyzer": "standard"}), &["straße 7", "the r"]).await,
    });
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn the_analyzer_of_a_suggestion() {
    let index = index(1, json!({"s": {"type": "completion"}}), &docs()).await;
    let shown = suggested(
        &index,
        vec![
            (
                "keyword",
                starting("rolling", &json!({"analyzer": "keyword"})),
            ),
            (
                "two words",
                starting("rolling s", &json!({"analyzer": "keyword"})),
            ),
            ("same", starting("ny", &json!({"analyzer": "same"}))),
            (
                "stop",
                starting("the rolling", &json!({"analyzer": "no_the"})),
            ),
            ("none", starting("ny", &json!({"analyzer": "none"}))),
        ],
    )
    .await;
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(shown);
}
