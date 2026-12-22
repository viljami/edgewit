use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::error::ErrorKind;

fn index(dynamic: &str) -> IndexMeta {
    let mappings = Mappings::parse(&json!({
        "dynamic": dynamic,
        "properties": {
            "k": {"type": "keyword"},
            "l": {"type": "long"},
            "i": {"type": "integer"},
            "s": {"type": "short"},
            "b": {"type": "byte"},
            "d": {"type": "double"},
            "f": {"type": "float"},
            "flag": {"type": "boolean"},
            "ts": {"type": "date"},
            "epoch": {"type": "date", "format": "epoch_millis"},
            "title": {"type": "text", "fields": {"n": {"type": "long"}}},
            "meta": {"properties": {"a": {"type": "keyword"}, "inner": {"properties": {"x": {"type": "long"}}}}}
        }
    }))
    .unwrap();
    IndexMeta {
        mappings,
        ..IndexMeta::new("i").unwrap()
    }
}

fn check_json(dynamic: &str, document: &Value) -> Result<(), IndexError> {
    check(
        &Rules::of(&index(dynamic)),
        "1",
        document.as_object().unwrap(),
    )
}

#[rstest]
#[case::empty(b"", ErrorKind::ParseException, "request body is required")]
#[case::not_json(b"not json", ErrorKind::MapperParsingException, "failed to parse")]
#[case::array(b"[1]", ErrorKind::MapperParsingException, "failed to parse")]
#[case::null(b"null", ErrorKind::MapperParsingException, "failed to parse")]
#[case::trailing(br#"{"a":1} x"#, ErrorKind::MapperParsingException, "failed to parse")]
fn parse_refuses_anything_but_one_object(
    #[case] body: &[u8],
    #[case] kind: ErrorKind,
    #[case] reason: &str,
) {
    let error = parse(body).unwrap_err();
    assert_eq!((error.kind, error.reason.as_str()), (kind, reason));
}

#[test]
fn parse_returns_the_object() {
    assert_eq!(
        parse(br#" {"a": [1]} "#).unwrap(),
        *json!({"a": [1]}).as_object().unwrap()
    );
}

#[rstest]
#[case::coerced(json!({"k": 5, "l": "7", "i": 1.9, "s": -3, "b": 127, "d": "1.5", "f": 2, "flag": "true", "ts": "2024-01-02", "epoch": 1_700_000_000_000_i64}))]
#[case::arrays_and_nulls(json!({"k": ["a", true], "l": [1, null], "flag": false, "epoch": "1700000000000", "ts": null}))]
#[case::object_and_dotted(json!({"meta": {"a": "x", "inner": {"x": 1}}, "meta.inner.x": 2, "meta.a": null}))]
#[case::array_of_objects(json!({"meta": [{"a": "x"}, null, {"inner": [{"x": "3"}]}]}))]
#[case::empty_string_boolean(json!({"flag": ""}))]
#[case::text_with_multi_field(json!({"title": ["7", 8, null]}))]
fn accepted_documents(#[case] document: Value) {
    check_json("strict", &document).unwrap();
}

#[rstest]
#[case::root(json!({"k": "a", "extra": 1}), "mapping set to strict, dynamic introduction of [extra] within [_doc] is not allowed")]
#[case::object(json!({"meta": {"a": "x", "c": 1}}), "mapping set to strict, dynamic introduction of [c] within [meta] is not allowed")]
#[case::nested(json!({"meta": {"inner": {"y": 1}}}), "mapping set to strict, dynamic introduction of [y] within [meta.inner] is not allowed")]
#[case::dotted(json!({"meta.z": 1}), "mapping set to strict, dynamic introduction of [z] within [meta] is not allowed")]
fn strict_refuses_unmapped_fields(#[case] document: Value, #[case] reason: &str) {
    let error = check_json("strict", &document).unwrap_err();
    assert_eq!(error.kind, ErrorKind::StrictDynamicMappingException);
    assert_eq!(error.reason, reason);
}

#[test]
fn dynamic_false_skips_unmapped_fields_with_any_value() {
    check_json(
        "false",
        &json!({"extra": {"l": "abc"}, "meta": {"c": [1, {"x": true}]}}),
    )
    .unwrap();
}

#[test]
fn dynamic_false_still_checks_mapped_fields() {
    let error = check_json("false", &json!({"extra": 1, "l": "abc"})).unwrap_err();
    assert_eq!(error.kind, ErrorKind::MapperParsingException);
}

#[rstest]
#[case::long_text(json!({"l": "abc"}), "l", "long", "abc")]
#[case::long_bool(json!({"l": true}), "l", "long", "true")]
#[case::long_overflow(json!({"l": 9_223_372_036_854_775_808_u64}), "l", "long", "9223372036854775808")]
#[case::integer_overflow(json!({"i": 2_147_483_648_i64}), "i", "integer", "2147483648")]
#[case::short_overflow(json!({"s": 40000}), "s", "short", "40000")]
#[case::byte_overflow(json!({"b": 300}), "b", "byte", "300")]
#[case::byte_fraction_overflow(json!({"b": "128.5"}), "b", "byte", "128.5")]
#[case::double_text(json!({"d": "x"}), "d", "double", "x")]
#[case::float_overflow(json!({"f": "1e39"}), "f", "float", "1e39")]
#[case::boolean_word(json!({"flag": "yes"}), "flag", "boolean", "yes")]
#[case::boolean_number(json!({"flag": 1}), "flag", "boolean", "1")]
#[case::date_words(json!({"ts": "not-a-date"}), "ts", "date", "not-a-date")]
#[case::epoch_iso(json!({"epoch": "2024-01-02"}), "epoch", "date", "2024-01-02")]
#[case::keyword_object(json!({"k": {"x": 1, "y": {"z": [1, 2]}}}), "k", "keyword", "{x=1, y={z=[1, 2]}}")]
#[case::array_element(json!({"l": [1, "x"]}), "l", "long", "x")]
#[case::nested(json!({"meta": {"inner": {"x": "q"}}}), "meta.inner.x", "long", "q")]
#[case::multi_field(json!({"title": [1, true, "x"]}), "title.n", "long", "true")]
fn values_that_do_not_fit(
    #[case] document: Value,
    #[case] field: &str,
    #[case] type_name: &str,
    #[case] shown: &str,
) {
    let error = check_json("strict", &document).unwrap_err();
    assert_eq!(error.kind, ErrorKind::MapperParsingException);
    assert_eq!(
        error.reason,
        format!(
            "failed to parse field [{field}] of type [{type_name}] in document with id '1'. Preview of field's value: '{shown}'"
        )
    );
}

#[test]
fn an_object_field_refuses_a_concrete_value() {
    let error = check_json("strict", &json!({"meta": "flat"})).unwrap_err();
    assert_eq!(
        error.reason,
        "object mapping for [meta] tried to parse field [meta] as object, but found a concrete value"
    );
    let error = check_json("strict", &json!({"meta": {"inner": 1}})).unwrap_err();
    assert_eq!(
        error.reason,
        "object mapping for [meta.inner] tried to parse field [inner] as object, but found a concrete value"
    );
}

#[test]
fn a_dotted_key_cannot_walk_into_a_leaf() {
    let error = check_json("strict", &json!({"k.x": 1})).unwrap_err();
    assert_eq!(error.kind, ErrorKind::MapperParsingException);
    assert!(
        error
            .reason
            .contains("Existing mapping for [k] must be of type object but found [keyword]"),
        "{}",
        error.reason
    );
}
