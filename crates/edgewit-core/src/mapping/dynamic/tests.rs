use serde_json::{Map, Value, json};

use crate::mapping::Mappings;

fn object(value: Value) -> Map<String, Value> {
    let Value::Object(map) = value else {
        panic!("not an object: {value}")
    };
    map
}

/// The fields `document` adds to `mappings`, as a `PUT /{index}/_mapping` body.
fn added(mappings: &Value, document: Value) -> Option<Value> {
    Mappings::parse(mappings)
        .unwrap()
        .dynamic_fields(&object(document))
        .unwrap()
        .map(|update| update.render())
}

#[test]
fn values_get_opensearchs_default_types() {
    let document = json!({
        "name": "Ada", "count": 3, "ratio": 0.5, "ok": true, "at": "2026-12-17T21:14:00Z", "day": "2026-12-17",
        "year": "2026", "nothing": null, "tags": ["a", "b"], "empty": [], "owner": {"id": 7},
    });
    let keyword =
        json!({"type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}}});

    assert_eq!(
        added(&json!({"dynamic": true}), document),
        Some(json!({"properties": {
            "at": {"type": "date"}, "count": {"type": "long"}, "day": {"type": "date"}, "name": keyword,
            "ok": {"type": "boolean"}, "owner": {"properties": {"id": {"type": "long"}}}, "ratio": {"type": "float"},
            "tags": keyword, "year": keyword,
        }}))
    );
}

#[test]
fn only_new_fields_are_added_at_any_depth() {
    let mappings = json!({"dynamic": true, "properties": {
        "count": {"type": "keyword"}, "owner": {"properties": {"id": {"type": "long"}}},
    }});

    assert_eq!(
        added(
            &mappings,
            json!({"count": 3, "owner": {"id": 1, "name": "x"}, "owner.age": 4})
        ),
        Some(
            json!({"properties": {"owner": {"properties": {"age": {"type": "long"}, "name": {
                "type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}},
            }}}}})
        )
    );
    assert_eq!(
        added(&mappings, json!({"count": 3, "owner": {"id": 2}})),
        None
    );
}

#[test]
fn the_first_value_of_an_array_decides() {
    assert_eq!(
        added(
            &json!({"dynamic": true}),
            json!({"n": [null, 1, "x"], "o": [{"a": 1}, {"b": true}]})
        ),
        Some(json!({"properties": {
            "n": {"type": "long"}, "o": {"properties": {"a": {"type": "long"}, "b": {"type": "boolean"}}},
        }}))
    );
}

#[test]
fn the_default_adds_new_fields_as_opensearch_does() {
    assert_eq!(
        added(&json!({}), json!({"x": 1})),
        Some(json!({"properties": {"x": {"type": "long"}}}))
    );
}

#[test]
fn strict_and_false_add_nothing() {
    assert_eq!(added(&json!({"dynamic": "strict"}), json!({"x": 1})), None);
    assert_eq!(added(&json!({"dynamic": false}), json!({"x": 1})), None);
}

/// The type `value` gets as a new field under `mappings`, with its `print_format` when it has one.
fn typed(mappings: &Value, value: &Value) -> Value {
    added(mappings, json!({"f": value})).unwrap()["properties"]["f"].clone()
}

#[rstest::rstest]
#[case::slashes("2025/05/26", json!({"type": "date", "format": "yyyy/MM/dd HH:mm:ss||yyyy/MM/dd||epoch_millis", "print_format": "yyyy/MM/dd HH:mm:ss"}))]
#[case::slashes_with_time("2025/05/26 13:04:05", json!({"type": "date", "format": "yyyy/MM/dd HH:mm:ss||yyyy/MM/dd||epoch_millis", "print_format": "yyyy/MM/dd HH:mm:ss"}))]
#[case::slashes_with_zone("2025/05/26 13:04:05 +0200", json!({"type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}}}))]
#[case::year_month("2025-05", json!({"type": "date"}))]
#[case::number_is_never_a_date("2025", json!({"type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}}}))]
fn strings_are_detected_as_opensearch_detects_them(#[case] text: &str, #[case] field: Value) {
    assert_eq!(typed(&json!({}), &json!(text)), field);
}

#[rstest::rstest]
#[case::long("42", "long")]
#[case::plus("+5", "long")]
#[case::fraction("1.5", "float")]
#[case::suffix("5d", "float")]
#[case::too_big_for_long("9223372036854775808", "float")]
#[case::hex("0x10", "text")]
#[case::date_first("2025-05-26", "date")]
fn numeric_detection_types_numbers_in_strings(#[case] text: &str, #[case] kind: &str) {
    assert_eq!(
        typed(&json!({"numeric_detection": true}), &json!(text))["type"],
        kind
    );
}

#[test]
fn numeric_detection_reaches_new_objects() {
    let mappings = json!({"numeric_detection": true});
    assert_eq!(
        added(&mappings, json!({"o": {"x": "5", "y": {"z": "1.5"}}})),
        Some(json!({"properties": {"o": {"properties": {
            "x": {"type": "long"}, "y": {"properties": {"z": {"type": "float"}}},
        }}}}))
    );
}

#[test]
fn date_detection_off_keeps_dates_as_text() {
    assert_eq!(
        typed(&json!({"date_detection": false}), &json!("2025-05-26"))["type"],
        "text"
    );
}

#[rstest::rstest]
#[case::first_format("05/26/2025", json!({"type": "date", "format": "MM/dd/yyyy", "print_format": "MM/dd/yyyy"}))]
#[case::second_format("26-05-2025", json!({"type": "date", "format": "dd-MM-yyyy", "print_format": "dd-MM-yyyy"}))]
#[case::default_left_out("2025-05-26", json!({"type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}}}))]
fn dynamic_date_formats_replace_the_defaults(#[case] text: &str, #[case] field: Value) {
    let mappings = json!({"dynamic_date_formats": ["MM/dd/yyyy", "dd-MM-yyyy"]});
    assert_eq!(typed(&mappings, &json!(text)), field);
}

#[test]
fn the_first_matching_template_maps_a_new_field() {
    let mappings = json!({"dynamic_templates": [
        {"ids": {"match": "*_id", "mapping": {"type": "keyword"}}},
        {"longs": {"match_mapping_type": "long", "mapping": {"type": "integer"}}},
        {"strings": {"match_mapping_type": "string", "mapping": {"type": "{dynamic_type}", "fields": {"raw": {"type": "keyword"}}}}},
    ]});

    assert_eq!(
        added(
            &mappings,
            json!({"user_id": 5, "count": 3, "o": {"x_id": 2, "name": "x"}, "ok": true})
        ),
        Some(json!({"properties": {
            "count": {"type": "integer"},
            "o": {"properties": {"name": {"type": "text", "fields": {"raw": {"type": "keyword"}}}, "x_id": {"type": "keyword"}}},
            "ok": {"type": "boolean"},
            "user_id": {"type": "keyword"},
        }}))
    );
}

#[test]
fn a_date_template_keeps_the_detected_format() {
    let mappings = json!({"dynamic_templates": [{"d": {"match_mapping_type": "date", "mapping": {"type": "date"}}}]});

    assert_eq!(
        added(&mappings, json!({"a": "2025/05/26", "b": "2025-05-26"})),
        Some(json!({"properties": {
            "a": {"type": "date", "format": "yyyy/MM/dd HH:mm:ss||yyyy/MM/dd||epoch_millis", "print_format": "yyyy/MM/dd HH:mm:ss"},
            "b": {"type": "date"},
        }}))
    );
}

#[test]
fn an_object_template_decides_what_the_object_takes() {
    let mappings = json!({"dynamic_templates": [
        {"off": {"match": "off", "mapping": {"type": "object", "enabled": false}}},
        {"keywords": {"match_mapping_type": "string", "mapping": {"type": "keyword"}}},
    ]});

    assert_eq!(
        added(&mappings, json!({"off": {"a": 1}, "on": {"a": "x"}})),
        Some(json!({"properties": {
            "off": {"type": "object", "enabled": false},
            "on": {"properties": {"a": {"type": "keyword"}}},
        }}))
    );
}

#[rstest::rstest]
#[case::strict_maps_templated_fields(
    "strict_allow_templates",
    json!({"ka": "x", "b": "y"}),
    Some(json!({"properties": {"ka": {"type": "keyword"}}}))
)]
#[case::false_maps_templated_fields("false_allow_templates", json!({"ka": "x", "b": "y"}), Some(json!({"properties": {"ka": {"type": "keyword"}}})))]
#[case::a_new_object_needs_a_template_too("strict_allow_templates", json!({"o": {"ka": "x"}}), None)]
fn allow_templates_maps_only_what_a_template_matches(
    #[case] dynamic: &str,
    #[case] document: Value,
    #[case] update: Option<Value>,
) {
    let mappings = json!({"dynamic": dynamic, "dynamic_templates": [{"k": {"match": "k*", "mapping": {"type": "keyword"}}}]});

    assert_eq!(added(&mappings, document), update);
}

#[test]
fn a_template_type_that_does_not_exist_is_refused_as_opensearch_refuses_it() {
    let mappings = Mappings::parse(
        &json!({"dynamic_templates": [{"bad": {"match": "x", "mapping": {"type": "nope"}}}]}),
    )
    .unwrap();

    let error = mappings
        .dynamic_fields(&object(json!({"o": {"x": 1}})))
        .expect_err("refused");

    assert_eq!(error.reason, "failed to find type parsed [nope] for [x]");
}

/// The document is refused for them, or keeps them in its `_source` only.
#[test]
fn metadata_names_are_not_added() {
    let document = json!({"_id": "x", "_ignored": "y", "o": {"_id": 1}});
    assert_eq!(
        added(&json!({}), document),
        Some(json!({"properties": {"o": {"properties": {"_id": {"type": "long"}}}}}))
    );
}
