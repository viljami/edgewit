use rstest::rstest;

use super::*;

#[rstest]
#[case::nothing("", "Keep")]
#[case::keep("keep", "Keep")]
#[case::discard("discard", "Discard")]
#[case::an_empty_one("=", "Discard")]
#[case::another("=a", "Set(\"a\")")]
fn a_destination_has_a_routing(#[case] text: &str, #[case] expected: &str) {
    let routing = dest_routing(text).unwrap();
    assert_eq!(format!("{routing:?}"), expected);
}
