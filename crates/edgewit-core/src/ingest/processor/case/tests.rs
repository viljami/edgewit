//! `lowercase`, `uppercase`, `trim` and `urldecode`.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::tests::run;

#[rstest]
#[case::lowercase(json!({"lowercase": {"field": "a"}}), json!({"a": "AbC"}), Ok(json!({"a": "abc"})))]
#[case::list(json!({"uppercase": {"field": "a"}}), json!({"a": ["a", "b"]}), Ok(json!({"a": ["A", "B"]})))]
#[case::target(json!({"trim": {"field": "a", "target_field": "b"}}), json!({"a": " x "}), Ok(json!({"a": " x ", "b": "x"})))]
#[case::urldecode(json!({"urldecode": {"field": "a"}}), json!({"a": "a%20b+c%C3%A4"}), Ok(json!({"a": "a b cä"})))]
#[case::ignore_missing(json!({"lowercase": {"field": "a", "ignore_missing": true}}), json!({}), Ok(json!({})))]
#[case::ignore_null(json!({"lowercase": {"field": "a", "ignore_missing": true}}), json!({"a": null}), Ok(json!({"a": null})))]
#[case::missing(json!({"lowercase": {"field": "a"}}), json!({}), Err("field [a] not present as part of path [a]"))]
#[case::null(json!({"lowercase": {"field": "a.b"}}), json!({"a": {"b": null}}), Err("field [a.b] is null, cannot process it."))]
#[case::number(json!({"lowercase": {"field": "a"}}), json!({"a": 1}), Err("field [a] of type [java.lang.Integer] cannot be cast to [java.lang.String]"))]
#[case::map(json!({"lowercase": {"field": "a"}}), json!({"a": {}}), Err("field [a] of type [java.util.HashMap] cannot be cast to [java.lang.String]"))]
#[case::list_number(json!({"lowercase": {"field": "a"}}), json!({"a": ["A", 1]}), Err("value [1] of type [java.lang.Integer] in list field [a] cannot be cast to [java.lang.String]"))]
fn strings_change_as_opensearch_changes_them(
    #[case] processor: Value,
    #[case] source: Value,
    #[case] expected: Result<Value, &str>,
) {
    assert_eq!(run(&processor, &source), expected.map_err(str::to_owned));
}
