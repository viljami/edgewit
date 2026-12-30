use rstest::rstest;
use serde_json::json;

use super::*;

#[rstest]
#[case::offset(r#"{"shard":0,"mode":"offset","value":"7"}"#, Some(Start::Offset("7".to_owned())))]
#[case::number(r#"{"shard":0,"mode":"OFFSET","value":7}"#, Some(Start::Offset("7".to_owned())))]
#[case::shard_as_text(r#"{"shard":"0","mode":"offset","value":"7"}"#, Some(Start::Offset("7".to_owned())))]
#[case::time(r#"{"shard":0,"mode":"Timestamp","value":"9"}"#, Some(Start::Time(9)))]
#[case::no_number(r#"{"shard":0,"mode":"timestamp","value":"q"}"#, None)]
fn a_shard_is_told_where_to_go_on(#[case] entry: &str, #[case] expected: Option<Start>) {
    let resets = parse(format!(r#"{{"reset_settings":[{entry}]}}"#).as_bytes()).unwrap();
    assert_eq!(Reset::of(&resets, 0).unwrap().start(), expected);
    assert_eq!(Reset::of(&resets, 1), None);
}

#[test]
fn the_first_entry_of_a_shard_counts() {
    let body = br#"{"reset_settings":[{"shard":1,"mode":"offset","value":"a"},{"shard":1,"mode":"offset","value":"b"}]}"#;
    let resets = parse(body).unwrap();
    assert_eq!(Reset::of(&resets, 1).unwrap().value(), "a");
}

#[test]
fn a_body_may_say_nothing() {
    for body in ["", "{}", r#"{"reset_settings":[]}"#] {
        assert_eq!(parse(body.as_bytes()), Ok(Vec::new()), "{body}");
    }
}

/// What OpenSearch 3.10.1 says to these bodies.
#[rstest]
#[case::list("[]", "Expected START_OBJECT but got: START_ARRAY")]
#[case::text(r#""x""#, "Expected START_OBJECT but got: VALUE_STRING")]
#[case::field(r#"{"x":1}"#, "Unexpected field: x")]
#[case::no_list(r#"{"reset_settings":1}"#, "Expected START_ARRAY for 'reset_settings'")]
#[case::number_in_list(
    r#"{"reset_settings":[1]}"#,
    "Expected START_OBJECT for ResetSettings but got: VALUE_NUMBER"
)]
#[case::null_in_list(
    r#"{"reset_settings":[null]}"#,
    "Expected START_OBJECT for ResetSettings but got: VALUE_NULL"
)]
#[case::boolean_in_list(
    r#"{"reset_settings":[true]}"#,
    "Expected START_OBJECT for ResetSettings but got: VALUE_BOOLEAN"
)]
#[case::mode(
    r#"{"reset_settings":[{"shard":0,"mode":"x","value":"0"}]}"#,
    "Invalid value for 'mode': x"
)]
#[case::field_of_entry(
    r#"{"reset_settings":[{"z":1}]}"#,
    "Unexpected field in ResetSettings: z"
)]
#[case::no_value(
    r#"{"reset_settings":[{"shard":0,"mode":"offset"}]}"#,
    "Missing required fields in ResetSettings: shard=0, mode=OFFSET, value=null"
)]
#[case::no_shard(
    r#"{"reset_settings":[{"value":"0"}]}"#,
    "Missing required fields in ResetSettings: shard=-1, mode=null, value=0"
)]
#[case::shard_of_letters(r#"{"reset_settings":[{"shard":"a"}]}"#, "For input string: \"a\"")]
fn refused(#[case] body: &str, #[case] reason: &str) {
    assert_eq!(parse(body.as_bytes()).unwrap_err().reason, reason);
}

#[test]
fn the_first_place_of_a_shard_counts() {
    let body = json!({"reset_settings": [
        {"shard": 1, "mode": "offset", "value": "5"},
        {"shard": 1, "mode": "offset", "value": "6"},
        {"shard": 0, "mode": "timestamp", "value": "7"},
        {"shard": 2, "mode": "timestamp", "value": "q"},
    ]});
    let resets = parse(body.to_string().as_bytes()).unwrap();
    let expected = [(0, Start::Time(7)), (1, Start::Offset("5".to_owned()))];
    assert_eq!(places(&resets), BTreeMap::from(expected));
}
