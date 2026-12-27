use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    catalog::IndexMeta,
    document::{check, rules::Rules},
    error::told::told,
    mapping::Mappings,
};

fn checked(value: &Value) -> Result<(), String> {
    let mappings = json!({"properties": {"v": {"type": "version"}}});
    let index = IndexMeta {
        mappings: Mappings::parse(&mappings).unwrap(),
        ..IndexMeta::new("i").unwrap()
    };
    let document = json!({ "v": value });
    check(&Rules::of(&index), "1", document.as_object().unwrap()).map_err(|error| told(&error))
}

#[rstest]
#[case::version(json!("1.2.3-beta.1+7"))]
#[case::several(json!(["1.0.0", "2.0.0"]))]
#[case::nothing(json!(null))]
fn a_version_is_taken(#[case] value: Value) {
    assert_eq!(checked(&value), Ok(()));
}

#[rstest]
#[case::word(json!("latest"), "Invalid semantic version format: [latest]")]
#[case::number(json!(1.5), "Invalid semantic version format: [1.5]")]
#[case::among_others(json!(["1.0.0", ""]), "Version string cannot be null or empty")]
fn a_value_that_is_no_version_is_refused(#[case] value: Value, #[case] why: &str) {
    let refused = checked(&value).unwrap_err();
    assert!(
        refused.contains("failed to parse field [v] of type [version] in document with id '1'")
            && refused.ends_with(why),
        "{refused}"
    );
}

#[test]
fn an_object_is_no_version() {
    let refused = checked(&json!({"a": 1})).unwrap_err();
    assert!(refused.contains("of type [version]"), "{refused}");
}
