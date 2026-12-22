//! `json`.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::tests::{refusal, run};

#[rstest]
#[case::object(json!({"field": "a"}), json!({"a": "{\"x\":1}"}), Ok(json!({"a": {"x": 1}})))]
#[case::target(json!({"field": "a", "target_field": "b"}), json!({"a": "[1,2]"}), Ok(json!({"a": "[1,2]", "b": [1, 2]})))]
#[case::to_root(json!({"field": "a", "add_to_root": true}), json!({"a": "{\"x\":1,\"a\":2}", "x": 0}), Ok(json!({"x": 1, "a": 2})))]
#[case::root_not_map(json!({"field": "a", "add_to_root": true}), json!({"a": "[1]"}), Err("cannot add non-map fields to root of document"))]
#[case::string(json!({"field": "a"}), json!({"a": "\"str\""}), Ok(json!({"a": "str"})))]
#[case::number(json!({"field": "a"}), json!({"a": 12}), Ok(json!({"a": 12})))]
#[case::trailing(json!({"field": "a"}), json!({"a": "{\"x\":1} trailing"}), Ok(json!({"a": {"x": 1}})))]
#[case::null(json!({"field": "a"}), json!({"a": null}), Ok(json!({"a": null})))]
fn json_reads_text_as_opensearch_reads_it(
    #[case] options: Value,
    #[case] source: Value,
    #[case] expected: Result<Value, &str>,
) {
    assert_eq!(
        run(&json!({"json": options}), &source),
        expected.map_err(str::to_owned)
    );
}

#[test]
fn json_refuses_bad_text_and_a_target_with_add_to_root() {
    let refused = run(&json!({"json": {"field": "a"}}), &json!({"a": "{bad"})).unwrap_err();
    assert_eq!(
        refused,
        "JsonParseException: key must be a string at line 1 column 2"
    );
    assert_eq!(
        refusal(&json!({"json": {"field": "a", "target_field": "b", "add_to_root": true}})),
        "[target_field] Cannot set a target field while also setting `add_to_root` to true"
    );
}
