//! `timeout` as it is written into a search's body.

use rstest::rstest;

use super::with;

#[rstest]
#[case::no_body("", r#"{"timeout":"5s"}"#)]
#[case::empty(" { } \n", r#" { "timeout":"5s"}"#)]
#[case::in_place_of_the_first(
    r#"{"timeout": "1s", "query": {}}"#,
    r#"{                 "query": {},"timeout":"5s"}"#
)]
#[case::in_place_of_the_last(
    "{\"query\": {},\n\"timeout\" : \"1s\"}",
    "{\"query\": {} \n                ,\"timeout\":\"5s\"}"
)]
#[case::in_place_of_the_only_one(r#"{"timeout":"1,}s"}"#, r#"{                "timeout":"5s"}"#)]
#[case::beside_a_deeper_one(
    r#"{"a": {"timeout": 1}, "b": ["timeout", 2]}"#,
    r#"{"a": {"timeout": 1}, "b": ["timeout", 2],"timeout":"5s"}"#
)]
#[case::beside_a_text_with_quotes(
    r#"{"a": "\"timeout\": {", "timeouts": 1}"#,
    r#"{"a": "\"timeout\": {", "timeouts": 1,"timeout":"5s"}"#
)]
#[case::one_of_two(
    r#"{"timeout":1,"timeout":2}"#,
    r#"{            "timeout":2,"timeout":"5s"}"#
)]
#[case::not_an_object("[1]", "[1]")]
fn a_timeout_goes_at_the_end_of_the_body(#[case] body: &str, #[case] expected: &str) {
    assert_eq!(
        with(body.as_bytes(), "timeout", &"5s".into()),
        expected.as_bytes()
    );
}
