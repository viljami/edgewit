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
    assert_eq!(if_match.validate(true, true), Ok(()));
}

fn expecting(version: i64, kind: &str) -> IfVersion {
    let mut expected = IfVersion::default();
    expected.set_version(version);
    expected.set_type(kind).unwrap();
    expected
}

/// OpenSearch's reasons, without the numbers in front of them.
#[rstest]
#[case::external(
    expecting(5, "external"),
    true,
    true,
    "create operations only support internal versioning. use index instead;"
)]
#[case::unnamed(
    expecting(5, "external"),
    false,
    false,
    "an id must be provided if version type or value are set;"
)]
#[case::named(expecting(5, "external"), false, true, "")]
fn a_version_is_checked(
    #[case] version: IfVersion,
    #[case] create: bool,
    #[case] is_named: bool,
    #[case] why: &str,
) {
    let refused = IfMatch::at(version).validate(create, is_named).err();

    let reason = refused.map_or_else(String::new, |refused| refused.reason);
    assert_eq!(reason.trim_start_matches("Validation Failed: 1: "), why);
}

/// A generated id leaves no version to compare with, while an alias may still be asked for.
#[test]
fn a_generated_id_keeps_what_is_asked_of_the_alias() {
    let asked = IfMatch {
        alias_only: true,
        ..IfMatch::at(expecting(5, "external"))
    };

    let left = asked.unnamed();

    assert!(left.alias_only);
    assert_eq!(left.validate(true, false), Ok(()));
}
