use rstest::rstest;
use serde_json::json;

use super::object;

#[rstest]
#[case::alone(" {\"a\":1}\n")]
#[case::between_words("Here it is: {\"a\":1}. Good?")]
#[case::fenced("Sure:\n```json\n{\"a\":1}\n```\nSo {there}")]
#[case::fenced_without_an_end("```json\n{\"a\":1}")]
fn finds_the_object(#[case] text: &str) {
    assert_eq!(object(text).map(Into::into), Some(json!({"a": 1})));
}

#[rstest]
#[case::words("no object")]
#[case::the_wrong_way_round("} {")]
#[case::a_list("[1]")]
#[case::broken("{\"a\":")]
fn finds_none(#[case] text: &str) {
    assert_eq!(object(text), None);
}
