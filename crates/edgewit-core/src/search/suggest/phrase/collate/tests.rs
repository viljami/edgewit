use rstest::rstest;
use serde_json::json;

use super::*;
use crate::json_tree;

fn parsed(body: &Value) -> Result<Collate, IndexError> {
    Collate::parse(
        json_tree::parse(&body.to_string())
            .unwrap()
            .fields()
            .unwrap(),
    )
}

fn source(collate: &Collate) -> &str {
    collate.query.as_ref().unwrap().text().unwrap().0
}

#[rstest]
#[case::text(json!("{{suggestion}}"))]
#[case::source(json!({"source": "{{suggestion}}"}))]
#[case::inline(json!({"inline": "{{suggestion}}", "lang": "mustache", "params": {"a": 1}, "options": {}}))]
fn a_template_is_a_text_or_a_script(#[case] query: Value) {
    let collate = parsed(&json!({"query": query})).unwrap();
    assert_eq!(source(&collate), "{{suggestion}}");
    assert!(!collate.prune);
}

#[test]
fn an_object_is_a_template_too() {
    let collate = parsed(&json!({"query": {"source": {"term": {"k": "{{suggestion}}"}}}})).unwrap();
    assert_eq!(source(&collate), r#"{"term":{"k":"{{suggestion}}"}}"#);
}

#[test]
fn options_beside_the_query() {
    let collate = parsed(&json!({"params": {"a": 1}, "prune": "true"})).unwrap();
    let params = json!({"a": 1}).as_object().cloned().unwrap();
    assert_eq!(
        collate,
        Collate {
            query: None,
            params,
            prune: true
        }
    );
    let collate = parsed(&json!({"params": 5, "prune": false})).unwrap();
    assert_eq!(collate, Collate::default());
}

#[rstest]
#[case::prune(json!({"prune": 1}), "suggester[phrase][collate] prune must be either 'true' or 'false'")]
#[case::prune_text(json!({"prune": "yes"}), "suggester[phrase][collate] prune must be either 'true' or 'false'")]
#[case::unknown(json!({"x": 1}), "suggester[phrase][collate] doesn't support field [x]")]
#[case::number(json!({"query": 1}), "[1:10] [script] Expected START_OBJECT but was: VALUE_NUMBER")]
#[case::a_query(json!({"query": {"term": {}}}), "[1:11] [script] unknown field [term]")]
#[case::nothing(json!({"query": {}}), "must specify either [source] for an inline script or [id] for a stored script")]
#[case::stored_with_a_language(json!({"query": {"id": "s", "lang": "mustache"}}), "illegally specified <lang> for a stored script")]
#[case::stored_with_options(json!({"query": {"id": "s", "options": {"a": "b"}}}), "field [options] cannot be specified using a stored script")]
#[case::stored_and_written(json!({"query": {"id": "s", "source": "x"}}), "[1:29] [script] failed to parse field [source]")]
#[case::options(json!({"query": {"source": "x", "options": {"a": "b"}}}), "illegal compiler options [{a=b}] specified")]
fn what_is_refused(#[case] body: Value, #[case] reason: &str) {
    assert_eq!(parsed(&body).unwrap_err().reason, reason);
}
