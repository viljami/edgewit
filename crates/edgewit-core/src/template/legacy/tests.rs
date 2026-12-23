//! Templates for every index, how they are stored, and what Edgewit alone refuses. The compat tests (`legacy_templates.rs`)
//! have the rest.

use rstest::rstest;
use serde_json::{Value, json};

use super::{LegacyTemplate, LegacyTemplates, mappings::over, parse};
use crate::error::IndexError;

fn parsed(body: &Value) -> Result<LegacyTemplate, IndexError> {
    parse("t", body.to_string().as_bytes(), 0)
}

/// Templates of each name for some indices, with an order and settings.
fn stored(templates: &[(&str, &str, i32, Value)]) -> (tempfile::TempDir, LegacyTemplates) {
    let dir = tempfile::tempdir().unwrap();
    let all = LegacyTemplates::new(dir.path());
    for (name, pattern, order, settings) in templates {
        let body = json!({"index_patterns": [pattern], "order": order, "settings": settings});
        all.put(name, parsed(&body).unwrap(), true).unwrap();
    }
    (dir, all)
}

/// The settings of a new index `logs-1` with its own settings `own`.
fn settings(all: &LegacyTemplates, own: &Value) -> Value {
    let body = json!({ "settings": own }).to_string();
    let applied = all.apply("logs-1", body.as_bytes()).unwrap();
    serde_json::from_slice::<Value>(&applied).unwrap()["settings"].clone()
}

#[rstest]
#[case::shown(json!({}), json!({"index.number_of_replicas": "0", "index.refresh_interval": "7s"}))]
#[case::hidden(json!({"hidden": true}), json!({"index.hidden": "true", "index.refresh_interval": "7s"}))]
#[case::not_hidden(
    json!({"index.hidden": "false"}),
    json!({"index.hidden": "false", "index.number_of_replicas": "0", "index.refresh_interval": "7s"})
)]
fn a_hidden_index_gets_no_template_for_every_index(#[case] own: Value, #[case] expected: Value) {
    let (_dir, all) = stored(&[
        ("all", "*", 5, json!({"number_of_replicas": 0})),
        ("logs", "logs-*", 1, json!({"refresh_interval": "7s"})),
        ("other", "x*", 1, json!({"number_of_shards": 3})),
    ]);
    assert_eq!(settings(&all, &own), expected);
}

#[test]
fn the_highest_template_that_says_so_hides_an_index() {
    let (_dir, all) = stored(&[
        ("all", "*", 0, json!({"number_of_replicas": 0})),
        ("hides", "logs-*", 1, json!({"hidden": true})),
    ]);
    assert_eq!(settings(&all, &json!({})), json!({"index.hidden": "true"}));
    let shows = json!({"index_patterns": ["logs-*"], "order": 2, "settings": {"hidden": false}});
    all.put("shows", parsed(&shows).unwrap(), true).unwrap();
    let expected = json!({"index.hidden": "false", "index.number_of_replicas": "0"});
    assert_eq!(settings(&all, &json!({})), expected);
}

#[test]
fn a_body_stays_as_it_is_without_a_template() {
    let (_dir, all) = stored(&[("other", "x*", 1, json!({}))]);
    assert_eq!(all.apply("logs-1", b" no json").unwrap(), b" no json");
}

#[test]
fn templates_are_read_again() {
    let (dir, all) = stored(&[
        ("a", "a*", 1, json!({"number_of_shards": 2})),
        ("b", "b*", 2, json!({})),
    ]);
    let other = LegacyTemplates::new(dir.path());
    assert_eq!(other.get(None).unwrap(), all.get(None).unwrap());
    other.delete("a").unwrap();
    assert_eq!(all.get(Some("a")).unwrap().len(), 1);
    all.reload();
    assert_eq!(all.get(Some("a")).unwrap(), []);
    assert!(all.delete("a").is_err());
    all.delete("*").unwrap();
    all.delete("*").unwrap();
    assert_eq!(all.get(None).unwrap(), []);
}

#[rstest]
#[case::no_json("{", "Failed to parse content to map: ")]
#[case::no_object("[]", "request body must be a JSON object")]
#[case::mappings(
    r#"{"index_patterns": "a", "mappings": []}"#,
    "Malformed [mappings] section, should include an inner object"
)]
#[case::aliases(
    r#"{"index_patterns": "a", "aliases": []}"#,
    "Malformed [aliases] section, should include an inner object"
)]
#[case::settings(
    r#"{"index_patterns": "a", "settings": []}"#,
    "Malformed [settings] section, should include an inner object"
)]
#[case::typed_mappings(
    r#"{"index_patterns": "a", "mappings": {"_doc": {}}}"#,
    "The mapping definition cannot be nested under a type"
)]
#[case::alias_no_object(
    r#"{"index_patterns": "a", "aliases": {"q": 5}}"#,
    "No alias is specified"
)]
#[case::null_pattern(
    r#"{"index_patterns": ["a", null]}"#,
    "Malformed [template] value, should be a string or a list of strings"
)]
#[case::large_order(
    r#"{"index_patterns": "a", "order": 2147483648}"#,
    "For input string: \"2147483648\""
)]
#[case::large_version(
    r#"{"index_patterns": "a", "version": 2147483648}"#,
    "Malformed [version] value, should be an integer"
)]
#[case::alias_parameter(
    r#"{"index_patterns": "a", "aliases": {"q": {"foo": 1}}}"#,
    "unknown field [foo]"
)]
fn a_body_is_refused(#[case] body: &str, #[case] reason: &str) {
    let error = parse("t", body.as_bytes(), 0).unwrap_err();
    assert!(error.reason.starts_with(reason), "{}", error.reason);
}

#[test]
fn every_character_that_names_refuse_is_told() {
    for sign in [' ', '"', '\\', '<', '|', ',', '>', '/', '?'] {
        let body = json!({"index_patterns": [format!("a{sign}b")]});
        let error = parsed(&body).unwrap_err();
        assert!(
            error.reason.contains("the following characters"),
            "{sign}: {}",
            error.reason
        );
    }
}

#[rstest]
#[case::objects(json!({"a": 1, "o": {"x": 1}}), json!({"b": 2, "o": {"y": 2}}), json!({"a": 1, "b": 2, "o": {"x": 1, "y": 2}}))]
#[case::own_value(json!({"a": {"x": 1}}), json!({"a": 5}), json!({"a": 5}))]
#[case::lists(json!([1, 2]), json!([3, 1]), json!([1, 2, 3]))]
#[case::named(json!([{"a": {"x": 1}}, {"b": {}}]), json!([{"c": {}}, {"a": {"y": 2}}]), json!([{"c": {}}, {"a": {"x": 1, "y": 2}}, {"b": {}}]))]
#[case::one_with_two_names(json!([{"a": 1}]), json!([{"a": 2, "b": 3}]), json!([{"a": 1}, {"a": 2, "b": 3}]))]
fn mappings_go_over_others(#[case] under: Value, #[case] own: Value, #[case] expected: Value) {
    assert_eq!(over(&under, &own), expected);
}

#[test]
fn a_template_is_shown_with_every_section() {
    let body = json!({"index_patterns": "a*", "settings": {"number_of_shards": 2},
        "mappings": {"properties": {"a": {"type": "long"}}}, "aliases": {"q": {"routing": "r", "is_write_index": true}}});
    let template = parse("t", body.to_string().as_bytes(), 3).unwrap();
    let expected = json!({
        "order": 3, "index_patterns": ["a*"], "settings": {"index": {"number_of_shards": "2"}},
        "mappings": {"properties": {"a": {"type": "long"}}},
        "aliases": {"q": {"index_routing": "r", "search_routing": "r"}},
    });
    assert_eq!(template.render(false), expected);
    let flat = json!({"index.number_of_shards": "2"});
    assert_eq!(template.render(true)["settings"], flat);
}

#[test]
fn an_alias_may_have_the_name_of_the_index() {
    let (_dir, all) = stored(&[]);
    let body = json!({"index_patterns": ["logs-*"], "aliases": {"all-{index}": {}}});
    all.put("t", parsed(&body).unwrap(), true).unwrap();
    let applied: Value = serde_json::from_slice(&all.apply("logs-1", b"{}").unwrap()).unwrap();
    assert_eq!(applied["aliases"], json!({"all-logs-1": {}}));
}

#[test]
fn templates_that_cannot_be_read_are_an_error() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(super::FILE)).unwrap();
    assert!(LegacyTemplates::new(dir.path()).get(None).is_err());
}
