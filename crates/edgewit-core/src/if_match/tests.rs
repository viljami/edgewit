use rstest::rstest;
use serde_json::{Value, json};

use super::*;

#[rstest]
#[case::number(json!(7), 7)]
#[case::negative(json!(-2), -2)]
#[case::fraction(json!(1.7), 1)]
#[case::text(json!("7"), 7)]
#[case::text_with_a_fraction(json!("1.7"), 1)]
fn a_long_is_a_number_or_its_text(#[case] value: Value, #[case] long_value: i64) {
    assert_eq!(long(&value), Ok(long_value));
}

#[rstest]
#[case::word(json!("x"), r#"For input string: "x""#)]
#[case::empty(json!(""), r#"For input string: """#)]
#[case::trailing_text(json!("1.x"), r#"For input string: "1.x""#)]
fn anything_else_is_refused(#[case] value: Value, #[case] reason: &str) {
    assert_eq!(long(&value).unwrap_err().reason, reason);
}

/// OpenSearch's `UNASSIGNED_SEQ_NO`, -2, which some clients send with every write.
#[test]
fn an_unassigned_seq_no_is_no_condition() {
    let mut if_match = IfMatch::default();
    if_match.set_seq_no(-2).unwrap();
    if_match.set_primary_term(0).unwrap();

    assert!(!if_match.is_conditional());
    assert_eq!(if_match.validate(true), Ok(()));
}
