//! Calls for vectors.

use rstest::rstest;
use serde_json::json;

use super::*;

fn read(changes: &Value) -> Result<Call, Refusal> {
    let mut body = json!({"text_docs": ["a", 1]});
    for (name, value) in changes.as_object().unwrap() {
        body[name] = value.clone();
    }
    Call::read(&body)
}

#[rstest]
#[case::all(json!({}), json!([{"name": "sentence_embedding", "data_type": "FLOAT32", "shape": [2], "data": [0.1, -2.0]}]))]
#[case::by_name(
    json!({"target_response": ["x", "sentence_embedding"]}),
    json!([{"name": "sentence_embedding", "data_type": "FLOAT32", "shape": [2], "data": [0.1, -2.0]}])
)]
#[case::by_place(
    json!({"target_response_positions": [1, 0], "return_number": true}),
    json!([{"name": "sentence_embedding", "data_type": "FLOAT32", "shape": [2], "data": [0.1, -2.0]}])
)]
#[case::without_numbers(
    json!({"return_number": false}),
    json!([{"name": "sentence_embedding", "data_type": "FLOAT32", "shape": [2]}])
)]
#[case::another_name(json!({"target_response": ["x"]}), json!([]))]
#[case::another_place(json!({"target_response_positions": [1]}), json!([]))]
fn the_wanted_part_of_an_answer_is_given(#[case] changes: Value, #[case] expected: Value) {
    let output = read(&changes).unwrap().output(&[0.1, -2.0]);
    assert_eq!((json!(output.tensors), output.status), (expected, None));
}

#[rstest]
#[case::no_texts(json!({"text_docs": []}), "Empty text docs")]
#[case::texts_are_missing(json!({"text_docs": null}), "Empty text docs")]
#[case::bytes(json!({"return_bytes": true}), "[return_bytes] is not supported by Edgewit")]
#[case::another_kind(json!({"parameters": {"content_type": "x"}}), "[content_type] is [query] or [passage], not [X]")]
fn other_calls_are_refused(#[case] changes: Value, #[case] reason: &str) {
    assert_eq!(read(&changes), Err(Refusal::bad(reason)));
}

#[rstest]
#[case::question(json!({"content_type": "query"}), Ok(["q: a", "q: 1"]))]
#[case::document(json!({"content_type": "PASSAGE"}), Ok(["p: a", "p: 1"]))]
#[case::not_said(json!({}), Err(()))]
#[case::nothing(Value::Null, Err(()))]
fn a_model_may_want_a_word_before_a_text(
    #[case] parameters: Value,
    #[case] expected: Result<[&str; 2], ()>,
) {
    let config = json!({"query_prefix": "q: ", "passage_prefix": "p: "});
    let call = read(&json!({"parameters": parameters})).unwrap();
    let texts = call.prefixed(config.as_object()).map_err(drop);
    assert_eq!(
        texts,
        expected.map(|texts| texts.map(str::to_owned).to_vec())
    );
}

#[test]
fn a_model_without_such_words_gets_the_texts_as_they_are() {
    let call = Call::new(vec!["a".to_owned()], Kind::Passage);
    let config = json!({"query_prefix": null});
    assert_eq!(call.prefixed(config.as_object()).unwrap(), ["a"]);
    assert_eq!(call.prefixed(None).unwrap(), ["a"]);
    let config = json!({"query_prefix": "q: "});
    assert_eq!(
        call.prefixed(config.as_object()).unwrap(),
        ["a"],
        "only questions get one"
    );
}

#[test]
fn only_vectors_are_made() {
    assert_eq!(check("text_embedding"), Ok(()));
    assert_eq!(check("REMOTE"), Ok(()));
    let refused = Refusal::bad("The model runs [text_embedding], not [sparse_encoding]");
    assert_eq!(check("sparse_encoding"), Err(refused));
}
