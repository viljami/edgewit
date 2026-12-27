use rstest::rstest;
use serde_json::{Value, json};

use super::{ratings, said};
use crate::prompt::Scale;

#[rstest]
#[case::response(json!({"response": "a"}), "a")]
#[case::choices(json!({"choices": [{"message": {"content": "b"}}]}), "b")]
fn a_model_says(#[case] data: Value, #[case] expected: &str) {
    assert_eq!(said(&data), Ok(expected));
}

#[test]
fn a_model_says_nothing_that_can_be_read() {
    let why = said(&json!({"a": 1, "response": {}})).expect_err("no text");
    assert!(
        why.ends_with("these fields instead: [a, response]"),
        "{why}"
    );
}

#[rstest]
#[case::as_asked(
    r#"{"ratings": [{"id": "1", "rating_score": 0.5}, {"id": "2", "rating_score": 1}]}"#
)]
#[case::only_the_list(r#"[{"id": "1", "rating_score": 0.5}, {"id": "2", "rating_score": 1}]"#)]
#[case::markdown(
    "Sure!\n```json\n{\"ratings\": [{\"id\": \"1\", \"rating_score\": 0.5}, {\"id\": 2, \"rating_score\": 1}]}\n```\nBye {x}"
)]
#[case::after_other_brackets(
    r#"As [1] says {so}: [{"id": "1", "rating_score": 0.5}, {"id": "2", "rating_score": 1}]"#
)]
fn ratings_are_found(#[case] text: &str) {
    let found = ratings(text, Scale::Score).expect("ratings");
    let found: Vec<(&str, f64)> = found
        .iter()
        .map(|(id, rating)| (id.as_str(), *rating))
        .collect();
    assert_eq!(found, [("1", 0.5), ("2", 1.0)]);
}

#[test]
fn one_rating_alone_counts() {
    let found = ratings(r#"{"id": "1", "rating_score": 0.5}"#, Scale::Score).expect("ratings");
    assert_eq!(
        found.into_iter().collect::<Vec<_>>(),
        [("1".to_owned(), 0.5)]
    );
}

#[rstest]
#[case::no_text("")]
#[case::words("I cannot do that.")]
#[case::another_object(r#"{"a": 1}"#)]
#[case::no_ratings(r#"{"ratings": []}"#)]
#[case::numbers("[1, 2]")]
fn there_are_no_ratings(#[case] text: &str) {
    assert_eq!(ratings(text, Scale::Score).map(|found| found.len()), Ok(0));
}

#[rstest]
#[case::relevant("RELEVANT", 1.0)]
#[case::irrelevant("IRRELEVANT", 0.0)]
fn a_binary_rating(#[case] word: &str, #[case] expected: f64) {
    let text = json!([{"id": "1", "rating_score": word}]).to_string();
    let found = ratings(&text, Scale::Binary).expect("ratings");
    assert_eq!(found.into_values().collect::<Vec<_>>(), [expected]);
}

#[rstest]
#[case::no_score(Scale::Score, json!({"id": "1"}), "Missing rating_score field in LLM response. Ensure the prompt template asks the LLM to return JSON with 'rating_score' field.")]
#[case::a_word(Scale::Score, json!({"id": "1", "rating_score": "x"}), "Invalid rating_score type for SCORE0_1. Expected Number. Value: \"x\"")]
#[case::another_word(Scale::Binary, json!({"id": "1", "rating_score": "MAYBE"}), "Invalid binary rating value: \"MAYBE\". Expected RELEVANT or IRRELEVANT")]
#[case::a_number(Scale::Binary, json!({"id": "1", "rating_score": 1}), "Invalid binary rating value: 1. Expected RELEVANT or IRRELEVANT")]
#[case::no_id(Scale::Score, json!({"rating_score": 1}), "Missing id field in LLM response.")]
fn a_rating_that_cannot_be_used(#[case] scale: Scale, #[case] rating: Value, #[case] why: &str) {
    assert_eq!(
        ratings(&json!([rating]).to_string(), scale),
        Err(why.to_owned())
    );
}
