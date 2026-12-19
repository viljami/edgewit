//! `csv`.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::tests::{refusal, run};

#[rstest]
#[case(json!({"target_fields": ["a", "b", "c"]}), "1,\"x,y\",3", Ok(json!({"a": "1", "b": "x,y", "c": "3"})))]
#[case(json!({"target_fields": ["a", "b"], "separator": ";", "quote": "'", "trim": true}), " 1 ; 'q;r' ",
    Ok(json!({"a": "1", "b": "q;r"})))]
#[case(json!({"target_fields": ["a", "b", "c"], "empty_value": "E"}), "1,,", Ok(json!({"a": "1", "b": "E"})))]
#[case(json!({"target_fields": ["a", "b", "c"]}), "1,,", Ok(json!({"a": "1"})))]
#[case(json!({"target_fields": ["a"]}), "1,2,3", Ok(json!({"a": "1"})))]
#[case(json!({"target_fields": ["a", "b"]}), "\"a\"\"b\",c", Ok(json!({"a": "a\"b", "b": "c"})))]
#[case(json!({"target_fields": ["a", "b"], "trim": true}), " \"a\" , b ", Ok(json!({"a": "a", "b": "b "})))]
#[case(json!({"target_fields": ["a", "b"]}), " \"a\" , b ", Ok(json!({"a": "a", "b": " b "})))]
#[case(json!({"target_fields": ["a.b", "c"]}), "x,y", Ok(json!({"a": {"b": "x"}, "c": "y"})))]
#[case(json!({"target_fields": ["a", "b"]}), "", Ok(json!({})))]
#[case(json!({"target_fields": ["a", "b"]}), "\"un", Err("Unmatched quote"))]
#[case(json!({"target_fields": ["a", "b"]}), "\"a\"b,c", Err("character 'b' after quoted field at 3"))]
#[case(json!({"target_fields": ["a", "b"]}), "a\"b,c", Err("Illegal character inside unquoted field at 1"))]
#[case(json!({"target_fields": ["a", "b"]}), "a,b\nc,d", Err("Illegal character inside unquoted field at 3"))]
fn csv_reads_a_line_as_opensearch_does(
    #[case] options: Value,
    #[case] line: &str,
    #[case] expected: Result<Value, &str>,
) {
    let mut options = options;
    options["field"] = json!("m");
    let out = run(&json!({"csv": options}), &json!({"m": line})).map(|mut out| {
        out.as_object_mut().unwrap().remove("m");
        out
    });
    assert_eq!(out, expected.map_err(str::to_owned));
}

#[rstest]
#[case(json!({"field": "m", "target_fields": []}), "[target_fields] target fields list can't be empty")]
#[case(json!({"field": "m", "target_fields": ["a"], "separator": ";;"}), "[separator] separator has to be single character like , or ;")]
#[case(json!({"field": "m", "target_fields": ["a"], "quote": ""}), "[quote] quote has to be single character like \" or '")]
#[case(json!({"field": "m", "target_fields": "a"}), "[target_fields] property isn't a list, but of type [java.lang.String]")]
fn csv_refuses_bad_options(#[case] options: Value, #[case] reason: &str) {
    assert_eq!(refusal(&json!({"csv": options})), reason);
}
