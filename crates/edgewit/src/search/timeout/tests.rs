//! `timeout` as it is written into a search's body.

use rstest::rstest;

use super::with;

#[rstest]
#[case::no_body("", r#"{"timeout":"5s"}"#)]
#[case::empty(" { } \n", r#" { "timeout":"5s"}"#)]
#[case::last_so_it_wins(
    r#"{"timeout": "1s", "query": {}}"#,
    r#"{"timeout": "1s", "query": {},"timeout":"5s"}"#
)]
#[case::not_an_object("[1]", "[1]")]
fn a_timeout_goes_at_the_end_of_the_body(#[case] body: &str, #[case] expected: &str) {
    assert_eq!(
        with(body.as_bytes(), "timeout", &"5s".into()),
        expected.as_bytes()
    );
}
