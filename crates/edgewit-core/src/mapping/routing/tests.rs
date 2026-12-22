use rstest::rstest;
use serde_json::{Map, Value, json};

use super::{merge, parse, render};
use crate::error::ErrorKind;

#[rstest]
#[case::required(json!({"required": true}), true)]
#[case::optional(json!({"required": false}), false)]
#[case::as_text(json!({"required": "true"}), true)]
#[case::empty(json!({}), false)]
fn required_reads_as_a_boolean(#[case] value: Value, #[case] required: bool) {
    assert_eq!(parse(&value).unwrap(), required);
}

#[rstest]
#[case::not_boolean(
    json!({"required": "yes"}),
    ErrorKind::IllegalArgumentException,
    "Failed to parse value [yes] as only [true] or [false] are allowed."
)]
#[case::number(
    json!({"required": 1}),
    ErrorKind::IllegalArgumentException,
    "Failed to parse value [1] as only [true] or [false] are allowed."
)]
#[case::unknown(
    json!({"x": 1}),
    ErrorKind::MapperParsingException,
    "unknown parameter [x] on mapper [_routing] of type [null]"
)]
#[case::not_object(
    json!(true),
    ErrorKind::IllegalArgumentException,
    "[_parent] must be an object containing [type]"
)]
fn bad_values_are_refused_as_opensearch_refuses_them(
    #[case] value: Value,
    #[case] kind: ErrorKind,
    #[case] reason: &str,
) {
    let error = parse(&value).unwrap_err();
    assert_eq!((error.kind, error.reason.as_str()), (kind, reason));
}

#[test]
fn only_a_required_routing_is_shown() {
    let mut shown = Map::new();
    render(false, &mut shown);
    assert!(shown.is_empty());
    render(true, &mut shown);
    assert_eq!(
        Value::Object(shown),
        json!({"_routing": {"required": true}})
    );
}

#[rstest]
#[case::kept(false, None)]
#[case::same(true, Some(true))]
fn an_update_may_repeat_required(#[case] current: bool, #[case] update: Option<bool>) {
    assert!(merge(current, update).is_ok());
}

#[test]
fn an_update_may_not_change_required() {
    let error = merge(false, Some(true)).unwrap_err();
    assert_eq!(
        error.reason,
        "Mapper for [_routing] conflicts with existing mapper:\n\tCannot update parameter [required] from [false] \
         to [true]"
    );
}
