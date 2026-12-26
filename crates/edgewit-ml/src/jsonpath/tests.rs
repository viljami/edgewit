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
