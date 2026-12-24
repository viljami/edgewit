use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    catalog::IndexMeta,
    document::{Rules, check},
    error::{ErrorKind, IndexError},
    mapping::Mappings,
};

fn checked(document: &Value) -> Result<(), IndexError> {
    let mappings = Mappings::parse(&json!({"properties": {
        "r": {"type": "integer_range"},
        "d": {"type": "date_range"},
        "lax": {"type": "integer_range", "ignore_malformed": true},
        "strict": {"type": "integer_range", "coerce": false},
    }}));
    let meta = IndexMeta {
        mappings: mappings.unwrap(),
        ..IndexMeta::new("i").unwrap()
    };
    check(&Rules::of(&meta), "1", document.as_object().unwrap())
}

#[rstest]
#[case::range(json!({"r": {"gte": 1}}))]
#[case::ranges(json!({"r": [{"gte": 1}, {"gte": "2"}]}))]
#[case::null(json!({"r": null}))]
#[case::skipped_text(json!({"lax": {"gte": "a"}}))]
#[case::skipped_order(json!({"lax": {"gte": 2, "lte": 1}}))]
fn ranges_are_taken(#[case] document: Value) {
    checked(&document).unwrap();
}

#[rstest]
#[case::reversed(json!({"r": {"gte": 2, "lte": 1}}), "failed to parse field [r] of type [integer_range] in document with id '1'. Preview of field's value: 'null'", "min value (2) is greater than max value (1)")]
#[case::second(json!({"r": [{"gte": 1}, {"gte": "a"}]}), "failed to parse field [r] of type [integer_range] in document with id '1'. Preview of field's value: 'a'", "For input string: \"a\"")]
#[case::not_coerced(json!({"strict": {"gte": "1"}}), "failed to parse field [strict] of type [integer_range] in document with id '1'. Preview of field's value: '1'", "Integer value passed as String")]
#[case::object_for_a_date(json!({"d": {"gte": {"a": 1}}}), "failed to parse field [d] of type [date_range] in document with id '1'. Preview of field's value: '{a=1}'", "Can't get text on a START_OBJECT")]
#[case::list_for_a_date(json!({"d": {"gte": [1]}}), "failed to parse field [d] of type [date_range] in document with id '1'. Preview of field's value: '[1]'", "Can't get text on a START_ARRAY")]
fn what_is_no_range_is_refused(#[case] document: Value, #[case] reason: &str, #[case] why: &str) {
    let refused = checked(&document).unwrap_err();
    let cause = refused
        .detail
        .and_then(|detail| detail.caused_by)
        .map(|cause| cause.reason);
    assert_eq!((&*refused.reason, cause.as_deref()), (reason, Some(why)));
}

#[test]
fn ignore_malformed_does_not_skip_a_range_with_an_unknown_end() {
    let refused = checked(&json!({"lax": {"from": 1}})).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::MapperParsingException);
    assert_eq!(refused.reason, "failed to parse");
}
