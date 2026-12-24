use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{catalog::IndexMeta, error::ErrorKind};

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
            "h": {"type": "half_float"},
            "scaled": {"type": "scaled_float", "scaling_factor": 100},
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

#[rstest]
#[case::field(r#"{"a": 1, "a": 2}"#, "a")]
#[case::deeper(r#"{"o": [{"b": 1, "b": 2}]}"#, "b")]
fn parse_refuses_a_name_given_twice(#[case] body: &str, #[case] name: &str) {
    let error = parse(body.as_bytes()).unwrap_err();
    assert_eq!(error.kind, ErrorKind::MapperParsingException);
    let cause = error.detail.unwrap().caused_by.unwrap();
    assert!(
        cause.reason.contains(&object::twice(name)),
        "{}",
        cause.reason
    );
    // One that an older version kept.
    assert!(stored(body).is_ok());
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
#[case::half_float_overflow(json!({"h": 65520}), "h", "half_float", "65520")]
#[case::scaled_float_text(json!({"scaled": "NaN"}), "scaled", "scaled_float", "NaN")]
#[case::scaled_float_object(json!({"scaled": {"a": 1}}), "scaled", "scaled_float", "{a=1}")]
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

#[rstest]
#[case::long(json!({"l": "x"}))]
#[case::object_for_a_number(json!({"l": {"a": 1}}))]
#[case::date(json!({"ts": "x"}))]
#[case::scaled_float(json!({"scaled": "x"}))]
#[case::flag(json!({"flag": "x"}))]
#[case::object_for_a_keyword(json!({"k": {"a": 1}}))]
#[case::metadata(json!({"_ignored": "x"}))]
fn an_index_may_skip_what_does_not_fit(#[case] document: Value) {
    let mut index = index("strict");
    let document = document.as_object().unwrap();
    assert!(check(&Rules::of(&index), "1", document).is_err());

    index.mappings.skips.malformed = true;

    assert_eq!(check(&Rules::of(&index), "1", document), Ok(()));
}

#[rstest]
#[case::object(json!({"meta": 1}), "object mapping for [meta] tried to parse field [meta] as object, but found a concrete value")]
#[case::metadata(json!({"_ignored.a": 1}), "Could not dynamically add mapping for field [_ignored.a]. Existing mapping for [_ignored] must be of type object but found [_ignored].")]
#[case::under_a_leaf(json!({"l.a": 1}), "Could not dynamically add mapping for field [l.a]. Existing mapping for [l] must be of type object but found [long].")]
#[case::object_for_a_scaled_float(json!({"scaled": {"a": 1}}), "failed to parse")]
fn what_no_index_skips(#[case] document: Value, #[case] reason: &str) {
    let mut index = index("false");
    index.mappings.skips.malformed = true;

    let error = check(&Rules::of(&index), "1", document.as_object().unwrap()).unwrap_err();

    assert_eq!(error.reason, reason);
}

#[rstest]
#[case::text(json!("x"), Some("x"))]
#[case::null(json!(null), Some("null"))]
#[case::nested_list(json!([[], [5]]), Some("5"))]
#[case::empty(json!([]), None)]
fn a_document_does_not_say_what_it_ignored(#[case] value: Value, #[case] shown: Option<&str>) {
    let refused = check_json("true", &json!({"_ignored": value}))
        .err()
        .map(|error| (error.reason, error.root_cause));

    let expected = shown.map(|shown| {
        (
            format!("failed to parse field [_ignored] of type [_ignored] in document with id '1'. Preview of field's value: '{shown}'"),
            Some("Field [_ignored] is a metadata field and cannot be added inside a document. Use the index API request parameters.".to_owned()),
        )
    });
    assert_eq!(refused, expected);
}

#[rstest]
#[case::float(json!({"f": 1e40}), "Infinity")]
#[case::negative_float(json!({"f": -1e40}), "-Infinity")]
#[case::text(json!({"f": "x"}), "x")]
#[case::in_a_long(json!({"l": 1e40}), "1e+40")]
fn a_float_too_long_for_java_shows_as_infinite(#[case] document: Value, #[case] shown: &str) {
    let error = check_json("true", &document).unwrap_err();

    assert!(
        error.reason.ends_with(&format!("value: '{shown}'")),
        "{}",
        error.reason
    );
}

/// As OpenSearch has it, and a field of another type refuses it.
#[test]
fn an_empty_string_is_no_value_for_a_number() {
    assert_eq!(check_json("true", &json!({"l": "", "f": ["", 1]})), Ok(()));
    assert!(check_json("true", &json!({"ts": ""})).is_err());
}

#[rstest]
#[case::nothing(json!([]), None)]
#[case::nothing_nested(json!([[], [[]]]), None)]
#[case::a_value(json!("x"), Some("Cannot write to a field alias [a]."))]
#[case::null(Value::Null, Some("Cannot write to a field alias [a]."))]
#[case::something_beside_nothing(json!([[], "x"]), Some("Cannot write to a field alias [a]."))]
fn an_alias_takes_no_value(#[case] value: Value, #[case] reason: Option<&str>) {
    let mut meta = index("true");
    meta.mappings = Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"}, "a": {"type": "alias", "path": "k"}
    }}))
    .unwrap();
    let document = json!({ "a": value });
    let error = check(&Rules::of(&meta), "1", document.as_object().unwrap()).err();
    let cause = error.map(|error| error.detail.unwrap().caused_by.unwrap().reason);
    assert_eq!(cause.as_deref(), reason);
}

#[rstest]
#[case::text(json!({"f": "x"}), "[f] unexpected token [VALUE_STRING] in flat_object field value")]
#[case::number(json!({"f": [{"a": 1}, 5]}), "[f] unexpected token [VALUE_NUMBER] in flat_object field value")]
#[case::boolean(json!({"f": true}), "[f] unexpected token [VALUE_BOOLEAN] in flat_object field value")]
#[case::object_for_bytes(json!({"b": {"x": 1}}), "Malformed content, found extra data after parsing: END_OBJECT")]
fn a_flat_object_and_bytes_name_the_cause(#[case] document: Value, #[case] cause: &str) {
    let error = check_new_types(&document).unwrap_err();
    assert_eq!(error.kind, ErrorKind::MapperParsingException);
    assert_eq!(error.detail.unwrap().caused_by.unwrap().reason, cause);
}

#[rstest]
#[case::flat(json!({"f": {"a": [1, {"b": null}]}}))]
#[case::flat_list(json!({"f": [{"a": 1}, null, []]}))]
#[case::bytes_that_are_only_kept(json!({"b": ["not Base64", 5]}))]
#[case::checked_bytes(json!({"kept": "AQ=="}))]
fn a_flat_object_and_bytes_are_accepted(#[case] document: Value) {
    check_new_types(&document).unwrap();
}

#[test]
fn stored_bytes_are_checked() {
    let error = check_new_types(&json!({"kept": "AQ"})).unwrap_err();
    assert_eq!(
        error.reason,
        "failed to parse field [kept] of type [binary] in document with id '1'. Preview of field's value: 'AQ'"
    );
    assert_eq!(error.detail, None);
}

fn check_new_types(document: &Value) -> Result<(), IndexError> {
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "f": {"type": "flat_object"},
        "b": {"type": "binary"},
        "kept": {"type": "binary", "store": true},
    }}))
    .unwrap();
    check(&Rules::of(&meta), "1", document.as_object().unwrap())
}

/// Each value must fit the multi-fields too, and a list is read item by item.
#[rstest]
#[case::null(json!(null), None)]
#[case::nulls(json!([null, "7"]), None)]
#[case::list(json!(["7", "x"]), Some("failed to parse field [f.n] of type [long] in document with id '1'. Preview of field's value: 'x'"))]
#[case::reserved(json!(["7\u{1f}"]), Some("failed to parse"))]
fn values_fit_the_multi_fields(#[case] value: Value, #[case] refused: Option<&str>) {
    let mut meta = IndexMeta::new("multi").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {"f": {"type": "keyword", "fields": {
        "n": {"type": "long"},
        "c": {"type": "completion"},
    }}}}))
    .unwrap();
    let document = json!({ "f": value });
    let checked = check(&Rules::of(&meta), "1", document.as_object().unwrap());
    assert_eq!(checked.err().map(|error| error.reason).as_deref(), refused);
}

/// Two numbers are one point, and a `null` is a point only beside others, where it is none.
#[rstest]
#[case::null(json!(null), None)]
#[case::numbers(json!([1, 2]), None)]
#[case::points(json!([[1, 2], "3,4"]), None)]
#[case::one_of_several(json!(["1,2", "a"]), Some("unsupported symbol [a] in geohash [a]"))]
#[case::null_among_points(json!([[1, 2], null]), Some("geo_point expected"))]
fn the_points_of_a_geo_point(#[case] value: Value, #[case] cause: Option<&str>) {
    let mut meta = IndexMeta::new("points").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {"g": {"type": "geo_point"}}})).unwrap();
    let document = json!({ "g": value });
    let error = check(&Rules::of(&meta), "1", document.as_object().unwrap()).err();
    let found = error.and_then(|error| error.detail?.caused_by);
    assert_eq!(found.map(|cause| cause.reason).as_deref(), cause);
}

#[rstest]
#[case::the_same(json!("prod"), None)]
#[case::twice(json!(["prod", "prod"]), None)]
#[case::another(json!("test"), Some("constant keyword field [env] must have a value of [prod]"))]
#[case::another_in_a_list(json!(["prod", "test"]), Some("constant keyword field [env] must have a value of [prod]"))]
#[case::an_object(json!({"a": 1}), Some("Can't get text on a START_OBJECT"))]
fn a_document_may_only_repeat_a_constant(#[case] value: Value, #[case] cause: Option<&str>) {
    let mut meta = index("true");
    let constant = json!({"type": "constant_keyword", "value": "prod"});
    meta.mappings = Mappings::parse(&json!({"properties": {"env": constant}})).unwrap();
    let document = json!({ "env": value });
    let refused = check(&Rules::of(&meta), "1", document.as_object().unwrap());
    let why = refused.err().map(|error| {
        let cause = error.detail.and_then(|detail| detail.caused_by);
        cause.map_or(error.reason, |cause| cause.reason)
    });
    match cause {
        Some(cause) => assert!(why.as_ref().unwrap().starts_with(cause), "{why:?}"),
        None => assert_eq!(why, None),
    }
}
