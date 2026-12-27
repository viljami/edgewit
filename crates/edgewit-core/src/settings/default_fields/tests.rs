use rstest::rstest;
use serde_json::{Value, json};

use super::{DEFAULT_FIELD, shown};
use crate::settings::IndexSettings;

#[rstest]
#[case::one(json!("t"), Some(&["t"][..]), json!("t"))]
#[case::a_list(json!(["t^2", "u"]), Some(&["t^2", "u"][..]), json!(["t^2", "u"]))]
#[case::a_list_as_text(json!("t, u"), Some(&["t", "u"][..]), json!("t, u"))]
#[case::numbers(json!([5]), Some(&["5"][..]), json!(["5"]))]
#[case::no_field(json!([]), Some(&[][..]), json!([]))]
#[case::nothing(json!(""), None, json!(""))]
#[case::a_pattern(json!("*_text"), Some(&["*_text"][..]), json!("*_text"))]
#[case::every_field(json!("*"), None, json!("*"))]
#[case::every_field_among_others(json!(["t", "*"]), None, json!(["t", "*"]))]
fn fields_to_search(#[case] given: Value, #[case] expected: Option<&[&str]>, #[case] shows: Value) {
    let settings = IndexSettings::parse(&json!({"query.default_field": given})).unwrap();

    let fields = settings.default_fields();

    assert_eq!(
        fields,
        expected.map(|fields| fields.iter().map(ToString::to_string).collect())
    );
    let kept = &settings.without_effect[DEFAULT_FIELD];
    assert_eq!(shown(DEFAULT_FIELD, kept), shows);
}

#[test]
fn every_field_unless_said() {
    assert_eq!(IndexSettings::default().default_fields(), None);
}

#[test]
fn store_settings_are_lists() {
    assert_eq!(shown("index.store.preload", "[\"nvd\"]"), json!(["nvd"]));
}

/// Only some settings are lists.
#[test]
fn another_setting_stays_a_text() {
    assert_eq!(shown("index.search.default_pipeline", "[1]"), "[1]");
}
