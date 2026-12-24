//! Which paths a `flat_object` has. Its searches are in `search/tests/new_types.rs`, and its mappings and documents in the
//! compat tests (`flat_object.rs`).

use rstest::rstest;
use serde_json::{Value, json};

use super::{MAX_BYTES, MAX_PATHS, Paths, walk};
use crate::mapping::{FieldType, Mappings};

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "f": {"type": "flat_object", "index": false},
        "o": {"properties": {"f": {"type": "flat_object"}, "k": {"type": "keyword", "index": false}}},
        "fk": {"type": "keyword"},
        "a": {"type": "alias", "path": "f"},
        "p": {"properties": {"a": {"type": "alias", "path": "o.f"}, "k": {"type": "alias", "path": "fk"}}},
    }}))
    .unwrap()
}

#[rstest]
#[case::itself("f", Some("f"))]
#[case::path("f.a", Some("f"))]
#[case::deep_path("f.a.b.c", Some("f"))]
#[case::in_an_object("o.f", Some("o.f"))]
#[case::path_in_an_object("o.f.x", Some("o.f"))]
#[case::object("o", None)]
#[case::beside("fk", None)]
#[case::under_a_keyword("fk.x", None)]
#[case::unmapped("nope.f", None)]
fn a_path_belongs_to_its_flat_object(#[case] path: &str, #[case] expected: Option<&str>) {
    assert_eq!(mappings().flat(path), expected);
}

#[rstest]
#[case::alias("a", "f")]
#[case::path_of_an_alias("a.x.y", "f.x.y")]
#[case::path_of_an_alias_in_an_object("p.a.x", "o.f.x")]
#[case::alias_of_a_keyword("p.k", "fk")]
#[case::path_of_a_keywords_alias("p.k.x", "p.k.x")]
#[case::field("f.x", "f.x")]
#[case::unmapped("nope.x", "nope.x")]
fn an_alias_reaches_the_paths_of_its_target(#[case] path: &str, #[case] expected: &str) {
    assert_eq!(mappings().target(path), expected);
}

#[rstest]
#[case("f", false)]
#[case("f.x", false)]
#[case("o.f.x", true)]
#[case("o.k", false)]
#[case("fk", true)]
fn a_path_is_indexed_as_its_field_is(#[case] path: &str, #[case] expected: bool) {
    assert_eq!(mappings().is_indexed(path), expected);
}

#[test]
fn each_value_is_walked_with_its_path() {
    let value = json!({"a": ["x", null, ["y"]], "b": {"c": 1.5, "d.e": false, "g": {}}, "": "z"});
    let mut found = Vec::new();
    walk("f", &value, &mut |path, text| {
        found.push(format!("{path}: {text}"));
    });
    found.sort();
    assert_eq!(
        found,
        ["f.: z", "f.a: x", "f.a: y", "f.b.c: 1.5", "f.b.d.e: false"]
    );
}

#[rstest]
#[case(json!({}), json!({}))]
#[case(json!({"index": "true"}), json!({}))]
#[case(json!({"index": "false"}), json!({"index": false}))]
fn only_an_index_that_is_off_is_shown(#[case] params: Value, #[case] shown: Value) {
    let field = |params: &Value| {
        let mut field = json!({"type": "flat_object"});
        let params = params.as_object().unwrap().clone();
        field.as_object_mut().unwrap().extend(params);
        json!({"f": field})
    };
    let mappings = Mappings::parse(&json!({ "properties": field(&params) })).unwrap();
    assert_eq!(mappings.properties["f"], FieldType::FlatObject);
    assert_eq!(mappings.render()["properties"], field(&shown));
}

/// An object with as many `keys`, each with `value`.
fn wide(keys: usize, value: &Value) -> Value {
    let entries = (0..keys).map(|key| (key.to_string(), value.clone()));
    Value::Object(entries.collect())
}

#[rstest]
#[case::as_many_as_there_can_be(vec![wide(MAX_PATHS, &json!(1))], true)]
#[case::one_more(vec![wide(MAX_PATHS + 1, &json!(1))], false)]
#[case::the_same_ones_again(vec![wide(60_000, &json!(1)), json!([wide(60_000, &json!([1, 2]))])], true)]
#[case::nothing_in_them(vec![wide(MAX_PATHS + 1, &json!(null))], true)]
#[case::others(vec![wide(60_000, &json!(1)), json!({"a": wide(60_000, &json!(1))})], false)]
#[case::the_longest(vec![json!({"k".repeat(MAX_BYTES - "f.".len()): 1})], true)]
#[case::longer(vec![json!({"k".repeat(MAX_BYTES - "f".len()): 1})], false)]
#[case::long_ones(vec![json!({"k".repeat(1 << 20): wide(15, &json!(1))})], true)]
#[case::long_ones_too_often(vec![json!({"k".repeat(1 << 20): wide(16, &json!(1))})], false)]
#[case::a_long_one_with_many_values(vec![json!({"k".repeat(1 << 20): vec![1; 16]})], false)]
fn the_paths_of_a_document_have_a_limit(#[case] values: Vec<Value>, #[case] fits: bool) {
    let mut paths = Paths::default();
    let found = values.iter().try_for_each(|value| paths.add("f", value));
    assert_eq!(found.is_ok(), fits, "{found:?}");
}
