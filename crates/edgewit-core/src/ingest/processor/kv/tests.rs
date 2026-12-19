//! `kv`.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::tests::run;

#[rstest]
#[case(json!({"field_split": "&", "value_split": "=", "target_field": "t", "prefix": "p_", "include_keys": ["a", "b"], "exclude_keys": ["b"]}),
    json!({"m": "a=1&b=2&c=3"}), Ok(json!({"m": "a=1&b=2&c=3", "t": {"p_a": "1"}})))]
#[case(json!({"field_split": " ", "value_split": "=", "trim_key": "<>", "trim_value": "\"", "strip_brackets": true}),
    json!({"m": "<a>=\"x\" b=(y) c=[z] d=<w>"}),
    Ok(json!({"m": "<a>=\"x\" b=(y) c=[z] d=<w>", "a": "x", "b": "y", "c": "z", "d": "w"})))]
#[case(json!({"field_split": "\\s+", "value_split": "[:=]"}), json!({"m": "a:1   b=2=3 c="}),
    Ok(json!({"m": "a:1   b=2=3 c=", "a": "1", "b": "2=3", "c": ""})))]
#[case(json!({"field_split": " ", "value_split": "=", "target_field": "{{p}}"}), json!({"m": "a=1 a=2 m=3", "p": "q"}),
    Ok(json!({"m": "a=1 a=2 m=3", "p": "q", "q": {"a": ["1", "2"], "m": "3"}})))]
#[case(json!({"field_split": " ", "value_split": "="}), json!({"m": "a=1 m=3"}),
    Ok(json!({"m": ["a=1 m=3", "3"], "a": "1"})))]
#[case(json!({"field_split": " ", "value_split": "="}), json!({"m": "a=1 c"}),
    Err("field [m] does not contain value_split [=]"))]
#[case(json!({"field_split": " ", "value_split": "="}), json!({"m": "=c"}), Err("path cannot be null nor empty"))]
#[case(json!({"field_split": " ", "value_split": "="}), json!({"m": null}),
    Err("field [m] is null, cannot extract key-value pairs. "))]
#[case(json!({"field_split": " ", "value_split": "=", "ignore_missing": true}), json!({}), Ok(json!({})))]
fn kv_splits_pairs_as_opensearch_does(
    #[case] options: Value,
    #[case] source: Value,
    #[case] expected: Result<Value, &str>,
) {
    let mut options = options;
    options["field"] = json!("m");
    assert_eq!(
        run(&json!({"kv": options}), &source),
        expected.map_err(str::to_owned)
    );
}
