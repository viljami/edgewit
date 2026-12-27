//! What a path finds in a source, and what is left once it was removed.

use rstest::rstest;

use super::*;

fn source() -> Map<String, Value> {
    let source = json!({
        "n": 5, "null": null, "texts": ["a", "b"], "numbers": [1, 2],
        "o": {"p": {"q": 9}, "null": null, "texts": ["a"]},
        "list": [{"z": 1}, {"z": null}, 7, {"y": 2}, {"z": "c"}],
        "names": [{"z": "a"}, {"z": "b"}],
    });
    source.as_object().unwrap().clone()
}

#[rstest]
#[case::whole("n", Some(json!(5)))]
#[case::inner("o.p.q", Some(json!(9)))]
#[case::map("o.p", Some(json!({"q": 9})))]
#[case::numbers("numbers", Some(json!([1, 2])))]
#[case::texts_are_in_a_list("texts", Some(json!([["a", "b"]])))]
#[case::inner_texts_too("o.texts", Some(json!([["a"]])))]
#[case::of_a_list_what_each_has("list.z", Some(json!([1, "c"])))]
#[case::texts_of_a_list_are_not_in_another("names.z", Some(json!(["a", "b"])))]
#[case::of_a_list_nothing("list.x", None)]
#[case::null("null", None)]
#[case::inner_null("o.null", None)]
#[case::missing("x", None)]
#[case::inner_missing("o.x.q", None)]
#[case::below_a_number("n.x", None)]
fn a_path_finds_a_value(#[case] path: &str, #[case] expected: Option<Value>) {
    assert_eq!(value(&source(), path), expected);
}

#[rstest]
#[case::whole(json!({"a": 1, "b": 2}), "a", json!({"b": 2}))]
#[case::inner(json!({"a": {"b": 1, "c": 2}}), "a.b", json!({"a": {"c": 2}}))]
#[case::empty_ones_go_too(json!({"a": {"b": {"c": 1}}, "d": 2}), "a.b.c", json!({"d": 2}))]
#[case::missing(json!({"a": {"b": 1}}), "a.x", json!({"a": {"b": 1}}))]
#[case::in_a_list(json!({"a": [{"b": 1}]}), "a.b", json!({"a": [{"b": 1}]}))]
fn a_removed_value_leaves_no_empty_object(
    #[case] mut source: Value,
    #[case] path: &str,
    #[case] expected: Value,
) {
    remove(source.as_object_mut().unwrap(), path);
    assert_eq!(source, expected);
}
