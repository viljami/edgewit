//! `split`, `join` and `sort`.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::tests::{refusal, run};

#[rstest]
#[case::comma(json!({"split": {"field": "a", "separator": ","}}), json!({"a": ",x,,y,,"}), Ok(json!({"a": ["", "x", "", "y"]})))]
#[case::trailing(json!({"split": {"field": "a", "separator": ",", "preserve_trailing": true}}), json!({"a": ",x,,y,,"}), Ok(json!({"a": ["", "x", "", "y", "", ""]})))]
#[case::regex(json!({"split": {"field": "a", "separator": "\\s+"}}), json!({"a": "a  b c"}), Ok(json!({"a": ["a", "b", "c"]})))]
#[case::characters(json!({"split": {"field": "a", "separator": ""}}), json!({"a": "abc"}), Ok(json!({"a": ["a", "b", "c"]})))]
#[case::not_string(json!({"split": {"field": "a", "separator": ","}}), json!({"a": ["a,b"]}), Err("field [a] of type [java.util.ArrayList] cannot be cast to [java.lang.String]"))]
#[case::join(json!({"join": {"field": "a", "separator": "-", "target_field": "b"}}), json!({"a": ["x", 1, 1.5, true]}), Ok(json!({"a": ["x", 1, 1.5, true], "b": "x-1-1.5-true"})))]
#[case::join_not_list(json!({"join": {"field": "a", "separator": "-"}}), json!({"a": "x"}), Err("field [a] of type [java.lang.String] cannot be cast to [java.util.List]"))]
#[case::sort_numbers(json!({"sort": {"field": "a"}}), json!({"a": [3, 1, 2.5]}), Ok(json!({"a": [1, 2.5, 3]})))]
#[case::sort_desc(json!({"sort": {"field": "a", "order": "desc"}}), json!({"a": ["b", "a", "C"]}), Ok(json!({"a": ["b", "a", "C"]})))]
#[case::sort_not_list(json!({"sort": {"field": "a"}}), json!({"a": "x"}), Err("field [a] of type [java.lang.String] cannot be cast to [java.util.List]"))]
fn lists_are_made_and_changed_as_opensearch_does(
    #[case] processor: Value,
    #[case] source: Value,
    #[case] expected: Result<Value, &str>,
) {
    assert_eq!(run(&processor, &source), expected.map_err(str::to_owned));
}

#[test]
fn sort_refuses_an_unknown_order_and_mixed_values() {
    assert_eq!(
        refusal(&json!({"sort": {"field": "a", "order": "up"}})),
        "[order] Sort direction [up] not recognized. Valid values are: [asc, desc]"
    );
    let refused = run(&json!({"sort": {"field": "a"}}), &json!({"a": ["b", 1]})).unwrap_err();
    assert_eq!(
        refused,
        "field [a] holds values of different types, which cannot be sorted"
    );
}
