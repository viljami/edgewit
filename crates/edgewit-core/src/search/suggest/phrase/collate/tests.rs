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

#[rstest]
#[case::text(json!("{{suggestion}}"))]
#[case::source(json!({"source": "{{suggestion}}"}))]
#[case::inline(json!({"inline": "{{suggestion}}", "lang": "mustache", "params": {"a": 1}, "options": {}}))]
fn a_template_is_a_text_or_a_script(#[case] query: Value) {
    let collate = parsed(&json!({"query": query})).unwrap();
    assert_eq!(collate.query.as_deref(), Some("{{suggestion}}"));
    assert!(!collate.prune);
}

#[test]
fn an_object_is_a_template_too() {
    let collate = parsed(&json!({"query": {"source": {"term": {"k": "{{suggestion}}"}}}})).unwrap();
    assert_eq!(
        collate.query.as_deref(),
        Some(r#"{"term":{"k":"{{suggestion}}"}}"#)
    );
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
#[case::stored(
    json!({"query": {"id": "s"}}),
    "[id] [s] of [collate] is not supported by Edgewit yet: its template is a [source] in mustache"
)]
#[case::language(
    json!({"query": {"source": "1", "lang": "painless"}}),
    "[lang] [painless] of [collate] is not supported by Edgewit yet: its template is a [source] in mustache"
)]
fn what_is_refused(#[case] body: Value, #[case] reason: &str) {
    assert_eq!(parsed(&body).unwrap_err().reason, reason);
}
