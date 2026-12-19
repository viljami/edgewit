//! `foreach`.

use serde_json::json;

use super::super::tests::{run, run_with};

#[test]
fn each_element_goes_through_the_processor_as_ingest_value() {
    let processor =
        json!({"foreach": {"field": "a", "processor": {"uppercase": {"field": "_ingest._value"}}}});
    assert_eq!(
        run(&processor, &json!({"a": ["x", "y"]})),
        Ok(json!({"a": ["X", "Y"]}))
    );
    let processor = json!({"foreach": {"field": "a", "processor":
        {"set": {"field": "_ingest._value.k", "value": "{{_ingest._value.v}}!"}}}});
    assert_eq!(
        run(&processor, &json!({"a": [{"v": 1}, {"v": 2}]})),
        Ok(json!({"a": [{"v": 1, "k": "1!"}, {"v": 2, "k": "2!"}]}))
    );
}

#[test]
fn foreach_needs_a_list_unless_it_is_missing_and_ignored() {
    let processor =
        json!({"foreach": {"field": "a", "processor": {"uppercase": {"field": "_ingest._value"}}}});
    assert_eq!(
        run(&processor, &json!({"a": {"x": "y"}})),
        Err("field [a] of type [java.util.HashMap] cannot be cast to [java.util.List]".to_owned())
    );
    let ignoring = json!({"foreach": {"field": "a", "ignore_missing": true, "processor": {"uppercase": {"field": "_ingest._value"}}}});
    assert_eq!(run(&ignoring, &json!({})), Ok(json!({})));
}

#[test]
fn a_drop_inside_drops_the_document() {
    let processors = json!([{"foreach": {"field": "a", "processor": {"drop": {}}}}]);
    assert_eq!(run_with(&processors, &json!({"a": [1]}), &[]), Ok(None));
}
