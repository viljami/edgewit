//! What a model is asked for words, and what its answer has to be. The errors are those of OpenSearch 3.10.1.

use rstest::rstest;

use super::*;
use crate::tensor::answer;

#[rstest]
#[case::plain(json!({"text_docs": ["a", 5]}), false)]
#[case::no_format(json!({"text_docs": ["a", 5], "parameters": {}}), false)]
#[case::by_word(json!({"text_docs": ["a", 5], "parameters": {"sparse_embedding_format": "word"}}), false)]
#[case::by_number(json!({"text_docs": ["a", 5], "parameters": {"sparse_embedding_format": "TOKEN_ID"}}), true)]
fn a_call_has_texts_and_a_format(#[case] body: Value, #[case] is_by_id: bool) {
    let texts = vec!["a".to_owned(), "5".to_owned()];
    assert_eq!(Call::read(&body), Ok(Call { texts, is_by_id }));
}

#[rstest]
#[case::no_texts(json!({"text_docs": []}), "Empty text docs")]
#[case::format(json!({"text_docs": ["a"], "parameters": {"sparse_embedding_format": "x"}}), "[sparse_embedding_format] is [word] or [token_id], not [X]")]
fn a_wrong_call_is_refused(#[case] body: Value, #[case] reason: &str) {
    assert_eq!(Call::read(&body), Err(Refusal::bad(reason)));
}

#[test]
fn every_text_gets_its_words() {
    let words = |weight| vec![("a".to_owned(), weight), ("b".to_owned(), 2.0)];
    assert_eq!(
        answer(&[output("output", words(0.1)), output("", Vec::new())]),
        json!({"inference_results": [
            {"output": [{"name": "output", "dataAsMap": {"response": [{"a": 0.1, "b": 2.0}]}}]},
            {"output": [{"dataAsMap": {"response": [{}]}}]},
        ]})
    );
}

#[test]
fn the_words_are_in_the_response() {
    let answer = json!({"response": [{"a": 1, "b": 0.5}, {}]});
    let words = of(answer.as_object()).unwrap();
    assert_eq!(json!(words), answer["response"]);
}

#[rstest]
#[case::nothing(json!(null), "The inference result can not be null or empty.")]
#[case::no_response(json!({"x": 1}), "The model response is missing the required 'response' key. ")]
#[case::object(json!({"response": {"a": 1}}), "The model 'response' field must be a list of token-weight maps, but got: LinkedTreeMap. ")]
#[case::text(json!({"response": "a"}), "The model 'response' field must be a list of token-weight maps, but got: String. ")]
#[case::null(json!({"response": null}), "The model 'response' field must be a list of token-weight maps, but got: null. ")]
#[case::lists(json!({"response": [[1]]}), "Each element in the model 'response' must be a token-weight map, but got: ArrayList. ")]
#[case::whole_numbers(json!({"response": [1]}), "Each element in the model 'response' must be a token-weight map, but got: Integer. ")]
#[case::fractions(json!({"response": [1.5]}), "Each element in the model 'response' must be a token-weight map, but got: Double. ")]
#[case::truth(json!({"response": [true]}), "Each element in the model 'response' must be a token-weight map, but got: Boolean. ")]
#[case::weights(json!({"response": [{"a": "1"}]}), "The model token-weight map must have String keys and numeric values. ")]
fn another_answer_is_refused(#[case] answer: Value, #[case] reason: &str) {
    let refused = of(answer.as_object()).unwrap_err();
    assert_eq!(refused.status, 400);
    assert!(refused.reason.starts_with(reason), "{}", refused.reason);
}
