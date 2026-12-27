use rstest::rstest;
use serde_json::json;

use super::*;

#[test]
fn features_are_added_with_a_way_to_try_them() {
    let body = json!({
        "features": [{"name": "a", "template": "x"}],
        "validation": {"index": "i", "params": {"k": 1}}
    });
    let added = Added::parse(&body).expect("features");
    assert_eq!(added.features[0].name, "a");
    let validation = added.validation.expect("a validation");
    assert_eq!(
        (validation.index.as_str(), validation.params),
        ("i", json!({"k": 1}))
    );
}

#[test]
fn a_model_is_made_with_a_name() {
    let body = json!({"model": {"name": "m", "model": {"type": "t", "definition": {"a": 1}}}});
    let made = Made::parse(&body).expect("a model");
    assert_eq!((made.name.as_str(), made.model.kind.as_str()), ("m", "t"));
    assert_eq!(made.validation, None);
}

#[rstest]
#[case::nothing(json!({}), "Missing required value [model]")]
#[case::no_name(json!({"model": {"model": {}}}), "Missing required value [name]")]
#[case::no_definition(json!({"model": {"name": "m"}}), "Missing required value [model]")]
#[case::another_field(json!({"zz": 1}), "[create_model_from_set] unknown field [zz]")]
#[case::a_way_to_try_it_that_is_wrong(
    json!({"model": {"name": "m", "model": {"type": "t", "definition": {}}}, "validation": {"index": "i"}}),
    "[create_model_from_set] failed to parse field [validation]"
)]
fn a_model_that_is_not_complete_is_refused(#[case] body: Value, #[case] reason: &str) {
    assert_eq!(Made::parse(&body).expect_err("a refusal").reason, reason);
}
