//! Which texts a prefix finds, and in what order.

use serde_json::json;

use super::{add, index, starting, suggested, with};
use crate::{call::call, index::delete_index_quietly};

fn prizes() -> Vec<serde_json::Value> {
    vec![
        json!({"s": "Nobel Prize"}),
        json!({"s": {"input": ["Nobel Peace", "Peace, Nobel"], "weight": 10}}),
        json!({"s": ["Noble cause", {"input": "Nob hill", "weight": 3}]}),
        json!({"s": "noble-cause"}),
        json!({"s": "The 42 nobels"}),
        json!({"s": {"input": "Novel", "weight": 0}}),
        json!({"s": {"input": "nobel prize", "weight": "7"}}),
        json!({"n": 1}),
    ]
}

#[tokio::test]
async fn a_prefix_finds_the_texts_that_start_with_it() {
    let index = index(1, json!({"s": {"type": "completion"}}), &prizes()).await;
    let shown = suggested(
        &index,
        vec![
            ("the first letters", starting("no", &json!({}))),
            ("a word", starting("nobel", &json!({}))),
            ("in capitals", starting("NOBEL", &json!({}))),
            ("a word and a space", starting("nobel ", &json!({}))),
            ("two words", starting("nobel p", &json!({}))),
            ("two words in one", starting("nobelp", &json!({}))),
            ("other marks between", starting("nobel - pe", &json!({}))),
            ("numbers are no letters", starting("the 42 no", &json!({}))),
            ("a word that is not first", starting("prize", &json!({}))),
            ("all of it", starting("nobel prize", &json!({}))),
            ("more than all of it", starting("nobel prizes", &json!({}))),
            ("nothing", starting("", &json!({}))),
            ("a space", starting(" ", &json!({}))),
            ("a text", with(json!({"text": "nov"}), &json!({}))),
            (
                "a text and a prefix",
                with(json!({"text": "x", "prefix": "nov"}), &json!({})),
            ),
        ],
    )
    .await;
    delete_index_quietly(&index).await;
    assert_eq!(
        shown["a word"][1],
        json!([
            "Nobel Peace: 1 10.0",
            "nobel prize: 6 7.0",
            "Nobel Prize: 0 1.0"
        ])
    );
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn how_many_texts_there_are() {
    let docs: Vec<_> = (0..12)
        .map(|i| json!({"s": {"input": format!("a{}", i % 4), "weight": i / 2}}))
        .collect();
    let index = index(1, json!({"s": {"type": "completion"}}), &docs).await;
    let shown = suggested(
        &index,
        vec![
            (
                "five when it does not say",
                json!({"prefix": "a", "completion": {"field": "s"}}),
            ),
            ("three", starting("a", &json!({"size": 3}))),
            ("three as a text", starting("a", &json!({"size": "3"}))),
            ("two a shard", starting("a", &json!({"shard_size": 2}))),
            (
                "each once",
                starting("a", &json!({"skip_duplicates": true})),
            ),
            (
                "each once, three",
                starting("a", &json!({"skip_duplicates": "true", "size": 3})),
            ),
        ],
    )
    .await;
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(shown);
}

/// A deleted document is not suggested, nor is a text that its document no longer has.
#[tokio::test]
async fn deleted_documents_are_not_suggested() {
    let index = index(1, json!({"s": {"type": "completion"}}), &prizes()).await;
    let (status, _) = call("DELETE", &format!("/{index}/_doc/1?refresh=true"), None).await;
    assert!(status.is_success());
    let (status, _) = add(&index, "6", &json!({"s": "Nobody"})).await;
    assert!(status.is_success());
    let shown = suggested(&index, vec![("s", starting("nob", &json!({})))]).await;
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(shown);
}

/// The best of all shards and indices, each document once.
#[tokio::test]
async fn the_best_of_all_shards() {
    let docs: Vec<_> = (0..40)
        .map(|i| json!({"s": {"input": format!("word {}", i % 7), "weight": i * 7 % 40}}))
        .collect();
    let index = index(4, json!({"s": {"type": "completion"}}), &docs).await;
    let shown = suggested(
        &index,
        vec![
            ("all", starting("w", &json!({"size": 40}))),
            ("ten", starting("wo", &json!({"size": 10}))),
            (
                "each once",
                starting("w", &json!({"size": 4, "skip_duplicates": true})),
            ),
        ],
    )
    .await;
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(shown);
}
