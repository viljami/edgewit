use rstest::rstest;
use serde_json::json;

use super::*;

fn answer() -> Value {
    json!({
        "data": [{"embedding": [1, 2]}, {"embedding": [3]}, {"other": 1}],
        "a b": {"c": 5},
        "deep": {"x": 1, "in": {"x": 2, "list": [{"x": 3}]}},
        "nothing": null,
    })
}

#[rstest]
#[case::name("$.a b.c", Some(json!(5)))]
#[case::quoted("$['a b'][\"c\"]", Some(json!(5)))]
#[case::without_a_root("data[0].embedding", Some(json!([1, 2])))]
#[case::place("$.data[1].embedding[0]", Some(json!(3)))]
#[case::from_the_end("$.data[0].embedding[-1]", Some(json!(2)))]
#[case::before_the_start("$.data[-4]", None)]
#[case::beyond_the_end("$.data[3]", None)]
#[case::every("$.data[*].embedding", Some(json!([[1, 2], [3]])))]
#[case::every_field("$.a b.*", Some(json!([5])))]
#[case::every_of_none("$.data[*].nope", Some(json!([])))]
#[case::any_depth("$.deep..x", Some(json!([1, 2, 3])))]
#[case::null("$.nothing", Some(Value::Null))]
#[case::missing("$.nope", None)]
#[case::name_of_a_list("$.data.embedding", None)]
fn a_path_picks_values(#[case] path: &str, #[case] expected: Option<Value>) {
    assert_eq!(Path::parse(path).unwrap().read(&answer()), expected);
}

#[test]
fn the_root_is_everything() {
    assert_eq!(Path::parse("$").unwrap().read(&answer()), Some(answer()));
}

#[rstest]
#[case::filter("$.data[?(@.a)]")]
#[case::slice("$.data[0:1]")]
#[case::not_closed("$.data[")]
#[case::not_closed_name("$['a'")]
#[case::empty_name("$.")]
#[case::function("$.data.length()")]
fn other_paths_are_refused(#[case] path: &str) {
    let reason = format!("[{path}] is not a JSON path that Edgewit reads");
    assert_eq!(Path::parse(path), Err(Refusal::bad(reason)));
}

#[test]
fn a_path_is_written_with_brackets() {
    let path = Path::parse("$.data[*]..x[0]").unwrap();
    assert_eq!(path.to_string(), "$['data'][*]..['x'][0]");
}

#[rstest]
#[case::missing("$.data[*].other", json!([null, null, 1]))]
#[case::missing_in_an_object("$.nope", json!(null))]
#[case::there("$.a b.c", json!(5))]
fn the_last_name_can_count_as_null(#[case] path: &str, #[case] expected: Value) {
    let path = Path::parse(path).unwrap();
    assert_eq!(path.read_or_null(&answer()), Some(expected));
}

#[rstest]
#[case::around_it("$.nope.c")]
#[case::in_a_list("$.data.nope")]
#[case::place("$.data[7]")]
fn only_the_last_name_of_an_object_counts_as_null(#[case] path: &str) {
    let path = Path::parse(path).unwrap();
    assert_eq!(path.read_or_null(&answer()), None);
}

#[rstest]
#[case::name("a b.c", &["a b.c"])]
#[case::new_name("a b.new", &["a b.new"])]
#[case::new_around("new.c", &[])]
#[case::every("data.*.new", &["data.0.new", "data.1.new", "data.2.new"])]
#[case::every_name("deep.in.*", &["deep.in.list", "deep.in.x"])]
#[case::from_the_end("data[-1].other", &["data.2.other"])]
#[case::beyond_the_end("data[3]", &[])]
#[case::before_the_start("data[-4]", &[])]
#[case::any_depth("$..x", &[])]
fn a_path_has_places(#[case] path: &str, #[case] expected: &[&str]) {
    let mut places = Path::parse(path).unwrap().places(&answer());
    places.sort_unstable();
    assert_eq!(places, expected);
}

#[rstest]
#[case::name("$.a", json!({"a": 9, "l": [{"a": 2}, {"b": 3}]}))]
#[case::every("$.l[*].a", json!({"a": 1, "l": [{"a": 9}, {"b": 3}]}))]
#[case::every_name("$.l[1].*", json!({"a": 1, "l": [{"a": 2}, {"b": 9}]}))]
#[case::from_the_end("$.l[-1]", json!({"a": 1, "l": [{"a": 2}, 9]}))]
#[case::any_depth("$..a", json!({"a": 9, "l": [{"a": 9}, {"b": 3}]}))]
#[case::missing("$.new", json!({"a": 1, "l": [{"a": 2}, {"b": 3}]}))]
#[case::beyond_the_end("$.l[2]", json!({"a": 1, "l": [{"a": 2}, {"b": 3}]}))]
fn what_a_path_picks_can_be_replaced(#[case] path: &str, #[case] expected: Value) {
    let mut value = json!({"a": 1, "l": [{"a": 2}, {"b": 3}]});
    Path::parse(path).unwrap().set(&mut value, &json!(9));
    assert_eq!(value, expected);
}

#[rstest]
#[case::missing("ext.x.y", json!({"a": 1, "ext": {"x": {"y": {}}}}))]
#[case::there("a", json!({"a": 1}))]
#[case::within_a_number("a.b", json!({"a": 1}))]
#[case::until_a_place("ext[0].y", json!({"a": 1, "ext": {}}))]
fn objects_on_a_path_are_made(#[case] path: &str, #[case] expected: Value) {
    let mut value = json!({"a": 1});
    Path::parse(path).unwrap().make(&mut value);
    assert_eq!(value, expected);
}
