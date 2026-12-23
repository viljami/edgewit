//! The refusals are OpenSearch 3.10.1's.

use rstest::rstest;

use super::*;

#[test]
fn weights_are_numbers_in_strings() {
    let body = br#"{"_version": 7.9, "weights": {"a": "1", "b": " 2.5 ", "c": "0"}}"#;
    let (weights, version) = put("zone", body).unwrap();
    assert_eq!(version, 7);
    let weights: Vec<(&str, f64)> = weights.iter().map(|(name, w)| (&**name, *w)).collect();
    assert_eq!(weights, [("a", 1.0), ("b", 2.5), ("c", 0.0)]);
}

#[rstest]
#[case::nothing("", "Empty request body")]
#[case::an_empty_object("{}", "Empty request body")]
#[case::a_list("[1]", "Empty request body")]
#[case::weights_that_are_no_object(
    r#"{"weights": 5}"#,
    "failed to parse weighted routing request object  [weights], expected object"
)]
#[case::another_key(
    r#"{"y": {}, "_version": 1}"#,
    "failed to parse weighted routing request object [y]"
)]
#[case::a_version_in_a_string(
    r#"{"_version": "1"}"#,
    "failed to parse weighted routing request [zone], unknown type"
)]
#[case::a_weight_that_is_a_number(
    r#"{"weights": {"a": 1}}"#,
    "failed to parse weighted routing request attribute [null], unknown type"
)]
#[case::a_weight_that_is_no_number(r#"{"weights": {"a": "x"}}"#, "For input string: \"x\"")]
#[case::an_endless_weight(r#"{"weights": {"a": "NaN"}}"#, "For input string: \"NaN\"")]
#[case::neither(
    r#"{"weights": {}}"#,
    "Validation Failed: 1: Weights are missing;2: Version is missing;"
)]
#[case::no_version(
    r#"{"weights": {"a": "0"}}"#,
    "Validation Failed: 1: Version is missing;"
)]
#[case::more_than_half_away(
    r#"{"weights": {"b": "0", "a": "1", "c": "0"}, "_version": 1}"#,
    "Validation Failed: 1: There are too many attribute values [{a=1.0, b=0.0, c=0.0}] given zero weight [2]. Maximum expected number of routing weights having zero weight is [1];"
)]
fn a_change_is_refused(#[case] body: &str, #[case] reason: &str) {
    let refused = put("zone", body.as_bytes()).unwrap_err();
    assert_eq!(refused.reason, reason);
}

#[test]
fn half_of_the_values_may_be_away() {
    let body = br#"{"weights": {"a": "0", "b": "1"}, "_version": 1}"#;
    assert!(put("zone", body).is_ok());
}

#[rstest]
#[case::a_number(r#"{"_version": 3}"#, 3)]
#[case::a_string(r#"{"_version": "-1"}"#, -1)]
#[case::nothing("", -2)]
fn a_delete_names_the_version(#[case] body: &str, #[case] version: i64) {
    assert_eq!(delete(body.as_bytes()).unwrap(), version);
}

#[rstest]
#[case::an_empty_object("{}", "Empty request body")]
#[case::another_key(
    r#"{"x": 5}"#,
    "failed to parse delete weighted routing request body [x], unknown type"
)]
#[case::no_number(r#"{"_version": "x"}"#, "For input string: \"x\"")]
fn a_delete_is_refused(#[case] body: &str, #[case] reason: &str) {
    assert_eq!(delete(body.as_bytes()).unwrap_err().reason, reason);
}
