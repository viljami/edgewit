use rstest::rstest;
use serde_json::{Value, json};

use super::*;

fn mappings() -> Mappings {
    let mut mappings = Mappings::parse(&json!({"properties": {
        "n": {"type": "long"},
        "k": {"type": "keyword"},
        "f": {"type": "boolean"},
        "at": {"type": "date"},
        "g": {"type": "geo_point"},
        "t": {"type": "text", "fields": {"n": {"type": "long"}}},
        "lax": {"type": "long", "ignore_malformed": true},
        "user": {"properties": {"name": {"type": "keyword"}, "age": {"type": "long"}}},
        "items": {"type": "nested", "properties": {"x": {"type": "long"}}},
        "off": {"type": "object", "enabled": false}
    }}))
    .unwrap();
    mappings.skips.conflicts = true;
    mappings
}

fn conflicts(document: &Value) -> Conflicts {
    Conflicts::of(&mappings(), document.as_object().unwrap())
}

#[rstest]
#[case::text_for_a_number(json!({"n": "x"}), &["n"])]
#[case::one_of_a_list(json!({"n": [1, ["x"]]}), &["n"])]
#[case::object_for_a_value(json!({"n": {"a": 1}, "k": {"a": 1}, "t": {"a": 1}}), &["k", "n", "t"])]
#[case::dotted_under_a_value(json!({"n.a": 1}), &["n"])]
#[case::value_for_an_object(json!({"user": "kirk"}), &["user"])]
#[case::one_object_of_a_list(json!({"user": [{"name": "a"}, 5]}), &["user"])]
#[case::inside_an_object(json!({"user": {"name": "a", "age": "x"}}), &["user.age"])]
#[case::dotted_into_an_object(json!({"user.age": "x"}), &["user.age"])]
#[case::nested(json!({"items": [{"x": 1}, {"x": "y"}]}), &["items.x"])]
#[case::flag_date_and_point(json!({"f": "x", "at": "x", "g": "x!"}), &["at", "f", "g"])]
#[case::point_out_of_range(json!({"g": {"lat": 100, "lon": 0}}), &["g"])]
#[case::fits(json!({"n": ["1", 2.5, ""], "k": 1, "f": "true", "g": [1, 2], "user": {"age": 5}}), &[])]
#[case::null(json!({"n": null, "user": null, "items": [null], "g": [null]}), &[])]
#[case::the_field_skips_it_itself(json!({"lax": ["x", {"a": 1}]}), &[])]
#[case::not_of_a_sub_field(json!({"t": "x"}), &[])]
#[case::not_mapped(json!({"new": "x", "off": 5, "_id": 5}), &[])]
fn the_fields_that_conflict(#[case] document: Value, #[case] paths: &[&str]) {
    let found: Vec<String> = conflicts(&document).into_paths().collect();
    assert_eq!(found, paths);

    let mut strict = mappings();
    strict.skips.conflicts = false;
    assert_eq!(
        Conflicts::of(&strict, document.as_object().unwrap()),
        Conflicts::default()
    );
}

#[test]
fn a_conflict_covers_what_is_under_it() {
    let conflicts = conflicts(&json!({"user": 1, "items": {"x": "y"}}));

    for path in ["user", "user.name", "user.a.b", "items.x"] {
        assert!(conflicts.cover(path), "{path}");
    }
    for path in ["users", "use", "items", "items.xy", "name"] {
        assert!(!conflicts.cover(path), "{path}");
    }
    assert!(!Conflicts::default().cover("user"));
}
