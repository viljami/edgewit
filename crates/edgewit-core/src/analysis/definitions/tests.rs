//! The settings of `index.analysis` by their keys.

use serde_json::json;

use super::Definitions;

fn definitions() -> Definitions {
    let mut definitions = Definitions::default();
    definitions.set("filter.short.type", &json!("length"));
    definitions.set("filter.short.min", &json!(2));
    definitions.set("filter.few.stopwords", &json!(["a", 1]));
    definitions
}

#[test]
fn values_are_kept_as_strings() {
    assert_eq!(
        definitions().render(),
        json!({"filter": {"few": {"stopwords": ["a", "1"]}, "short": {"min": "2", "type": "length"}}})
    );
}

#[test]
fn null_takes_a_setting_out() {
    let mut definitions = definitions();
    definitions.set("filter.few.stopwords", &json!(null));

    let filters = definitions.components("filter").unwrap();

    assert_eq!(filters.keys().collect::<Vec<_>>(), [&"short"]);
    assert_eq!(filters["short"].int("min"), Ok(Some(2)));
}

#[test]
fn a_component_without_settings_is_refused() {
    let mut definitions = Definitions::default();
    definitions.set("filter.x", &json!("y"));

    assert_eq!(
        definitions.components("filter").unwrap_err().reason,
        "Failed to get setting group for [index.analysis.filter.] setting prefix and setting [index.analysis.filter.x] \
         because of a missing '.'"
    );
}
