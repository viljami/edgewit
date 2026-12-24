use rstest::rstest;
use serde_json::json;

use super::*;

#[rstest]
#[case::plain(json!({"a": "x"}), "a", &["x"])]
#[case::list(json!({"a": ["x", ["y", null], 1.5, 2, true]}), "a", &["x", "y", "1.5", "2", "true"])]
#[case::large(json!({"a": 1e10}), "a", &["1.0E10"])]
#[case::deep(json!({"a": [{"b": "x"}, {"c": "y"}, {"b": ["z"]}]}), "a.b", &["x", "z"])]
#[case::dots(json!({"a.b": "x"}), "a.b", &["x"])]
#[case::dots_inside(json!({"a": {"b.c": "x"}}), "a.b.c", &["x"])]
#[case::behind_a_null(json!({"a": null, "a.b": "x"}), "a.b", &["x"])]
#[case::the_shortest_key(json!({"a": {"c": "x"}, "a.b": "y"}), "a.b", &[])]
#[case::a_multi_field(json!({"a": "x"}), "a.raw", &["x"])]
#[case::object(json!({"a": {"b": "x"}}), "a", &[])]
#[case::missing(json!({"b": "x"}), "a", &[])]
fn values_at_a_path(
    #[case] source: serde_json::Value,
    #[case] path: &str,
    #[case] expected: &[&str],
) {
    assert_eq!(at(source.as_object().unwrap(), path), expected);
}
