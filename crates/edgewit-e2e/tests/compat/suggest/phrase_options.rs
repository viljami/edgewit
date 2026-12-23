//! What a `phrase` suggestion refuses.

use serde_json::{Value, json};

use super::on_a_new_index;

/// A `phrase` suggestion with these `options`.
fn with(options: &Value) -> Value {
    let mut phrase = json!({"field": "t.pairs"});
    for (name, value) in options.as_object().into_iter().flatten() {
        phrase[name] = value.clone();
    }
    json!({"s": {"text": "nobl prize", "phrase": phrase}})
}

#[tokio::test]
async fn options_out_of_range() {
    let shown = on_a_new_index(
        1,
        vec![
            ("size 0", with(&json!({"size": 0}))),
            ("max_errors 0", with(&json!({"max_errors": 0}))),
            ("confidence -1", with(&json!({"confidence": -1}))),
            ("gram_size 0", with(&json!({"gram_size": 0}))),
            ("token_limit 0", with(&json!({"token_limit": 0}))),
            (
                "real_word_error_likelihood 0",
                with(&json!({"real_word_error_likelihood": 0})),
            ),
            ("force_unigrams", with(&json!({"force_unigrams": "x"}))),
            ("another option", with(&json!({"foo": 1}))),
            ("another list", with(&json!({"foo": [1]}))),
            ("another object", with(&json!({"foo": {"a": 1}}))),
            ("no field", json!({"s": {"text": "x", "phrase": {}}})),
            ("one tag", with(&json!({"highlight": {"pre_tag": "a"}}))),
            ("another tag", with(&json!({"highlight": {"x": "a"}}))),
            ("no tags", with(&json!({"highlight": {}}))),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn smoothing_it_does_not_have() {
    let smooth = |smoothing: Value| with(&json!({"smoothing": smoothing}));
    let shown = on_a_new_index(
        1,
        vec![
            ("another", smooth(json!({"foo": {}}))),
            ("a number", smooth(json!({"laplace": 1}))),
            ("a sum other than 1", smooth(json!({"linear": {}}))),
            (
                "trigram_lambda -1",
                smooth(json!({"linear": {"trigram_lambda": -1}})),
            ),
            (
                "bigram_lambda -1",
                smooth(json!({"linear": {"bigram_lambda": -1}})),
            ),
            (
                "unigram_lambda -1",
                smooth(json!({"linear": {"unigram_lambda": -1}})),
            ),
            ("another lambda", smooth(json!({"linear": {"x": 1}}))),
            ("no object", smooth(json!("laplace"))),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn generators_it_cannot_use() {
    let one = |options: Value| {
        let mut generator = json!({"field": "t"});
        for (name, value) in options.as_object().into_iter().flatten() {
            generator[name] = value.clone();
        }
        with(&json!({"direct_generator": [generator]}))
    };
    let shown = on_a_new_index(
        1,
        vec![
            ("no field", with(&json!({"direct_generator": [{}]}))),
            ("an object", with(&json!({"direct_generator": {}}))),
            ("a number", with(&json!({"direct_generator": [1]}))),
            ("another option", one(json!({"x": 1}))),
            ("max_edits 4", one(json!({"max_edits": 4}))),
            ("size 0", one(json!({"size": 0}))),
            ("size", one(json!({"size": "x"}))),
            ("pre_filter", one(json!({"pre_filter": "nope"}))),
            ("post_filter", one(json!({"post_filter": "nope"}))),
            ("suggest_mode", one(json!({"suggest_mode": "ZZ"}))),
            ("string_distance", one(json!({"string_distance": "ZZ"}))),
            ("sort", one(json!({"sort": "zz"}))),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}
