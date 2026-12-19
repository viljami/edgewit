//! `grok`.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::tests::{refusal, run, run_with};

#[rstest]
#[case(json!({"field": "m", "patterns": ["%{NUMBER:a.b:float} %{NUMBER:[c][d]:long}"]}), json!({"m": "1.5 2"}),
    Ok(json!({"m": "1.5 2", "a": {"b": 1.5}, "[c][d]": 2})))]
#[case(json!({"field": "m", "patterns": ["%{FOO:x}"], "pattern_definitions": {"FOO": "f+"}}), json!({"m": "aff"}),
    Ok(json!({"m": "aff", "x": "ff"})))]
#[case(json!({"field": "m", "patterns": ["%{WORD:m}"]}), json!({"m": "x 12"}), Ok(json!({"m": "x"})))]
#[case(json!({"field": "m", "patterns": ["%{IP:x}"], "ignore_missing": true}), json!({"m": null}), Ok(json!({"m": null})))]
#[case(json!({"field": "m", "patterns": ["%{IP:x}"]}), json!({"m": "nope"}),
    Err("Provided Grok expressions do not match field value: [nope]"))]
#[case(json!({"field": "m", "patterns": ["%{IP:x}"]}), json!({"m": 5}),
    Err("field [m] of type [java.lang.Integer] cannot be cast to [java.lang.String]"))]
#[case(json!({"field": "m", "patterns": ["%{IP:x}"]}), json!({}), Err("field [m] not present as part of path [m]"))]
fn grok_sets_what_its_patterns_capture(
    #[case] options: Value,
    #[case] source: Value,
    #[case] expected: Result<Value, &str>,
) {
    assert_eq!(
        run(&json!({"grok": options}), &source),
        expected.map_err(str::to_owned)
    );
}

#[rstest]
#[case(&["%{IP:ip}", "%{WORD:w}"], "1")]
#[case(&["%{WORD:w}"], "0")]
fn trace_match_records_the_pattern_that_matched(#[case] patterns: &[&str], #[case] index: &str) {
    let processors = json!([
        {"grok": {"field": "m", "patterns": patterns, "trace_match": true}},
        {"set": {"field": "t", "value": "{{_ingest._grok_match_index}}"}}
    ]);
    let out = run_with(&processors, &json!({"m": "hello"}), &[])
        .unwrap()
        .unwrap();
    assert_eq!(out["t"], json!(index));
    assert_eq!(out["w"], json!("hello"));
}

#[rstest]
#[case(json!({"field": "m", "patterns": []}), "[patterns] List of patterns must not be empty")]
#[case(json!({"field": "m", "patterns": "x"}), "[patterns] property isn't a list, but of type [java.lang.String]")]
#[case(json!({"field": "m"}), "[patterns] required property is missing")]
#[case(json!({"field": "m", "patterns": ["%{NOPE:x}", "y"]}),
    "[patterns] Invalid regex pattern found in: [%{NOPE:x}, y]. Unable to find pattern [NOPE] in Grok's pattern dictionary")]
#[case(json!({"field": "m", "patterns": ["%{A:x}"], "pattern_definitions": {"A": "%{A}"}}),
    "[patterns] Invalid regex pattern found in: [%{A:x}]. circular reference in pattern [A][%{A}]")]
fn grok_refuses_bad_options(#[case] options: Value, #[case] reason: &str) {
    assert_eq!(refusal(&json!({"grok": options})), reason);
}
