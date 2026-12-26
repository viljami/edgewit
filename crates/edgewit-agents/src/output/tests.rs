use rstest::rstest;

use super::*;

fn params(pairs: &[(&str, &str)]) -> Params {
    let pairs = pairs.iter();
    pairs
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

fn text(text: &str) -> Output {
    Output::Text(text.to_owned())
}

fn parts() -> Output {
    Output::Parts(vec![
        json!({"name": "response", "dataAsMap": {"a": 1}}),
        json!({"name": "other", "result": "b"}),
    ])
}

#[rstest]
#[case::a_text(text("a"), "a", "a")]
#[case::a_value(Output::Value(json!({"a": 1})), r#"{"a":1}"#, r#"{"a":1}"#)]
#[case::a_text_in_json(Output::Value(json!("a")), "a", "a")]
#[case::parts(
    parts(),
    r#"{"inference_results":[{"output":[{"dataAsMap":{"a":1},"name":"response"},{"name":"other","result":"b"}]}]}"#,
    r#"{"a":1}"#
)]
#[case::a_part_with_a_text(Output::Parts(vec![part("a", "b")]), r#"{"inference_results":[{"output":[{"name":"a","result":"b"}]}]}"#, "b")]
#[case::no_parts(
    Output::Parts(Vec::new()),
    r#"{"inference_results":[{"output":[]}]}"#,
    ""
)]
fn an_output_is_text(#[case] output: Output, #[case] all: &str, #[case] short: &str) {
    assert_eq!(output.text(), all);
    assert_eq!(output.short(), short);
}

#[rstest]
#[case::no_filter(&[], r#"{"a":"b"}"#, r#"{"a":"b"}"#)]
#[case::a_text(&[("output_filter", "$.a")], r#"{"a":"b"}"#, "b")]
#[case::a_list(&[("output_filter", "$.a")], r#"{"a":[1]}"#, "[1]")]
#[case::not_there(&[("output_filter", "$.x")], r#"{"a":"b"}"#, r#"{"a":"b"}"#)]
#[case::no_json(&[("output_filter", "$.a")], "words", "words")]
#[case::no_path(&[("output_filter", "$[")], r#"{"a":"b"}"#, r#"{"a":"b"}"#)]
fn a_part_of_an_output(#[case] asked: &[(&str, &str)], #[case] all: &str, #[case] found: &str) {
    assert_eq!(text(all).filtered(&params(asked)), text(found));
}

#[test]
fn the_only_output_is_the_response() {
    let wanted = vec![json!({"name": "response", "result": "a"})];
    assert_eq!(text("a").alone(), wanted);
    assert_eq!(Output::Parts(wanted.clone()).alone(), wanted);
}

#[rstest]
#[case::by_its_name(&[], text("a"), json!([{"name": "t", "result": "a"}]))]
#[case::a_part(&[("output_filter", "$.a")], text(r#"{"a":"b"}"#), json!([{"name": "t.output", "result": "b"}]))]
#[case::parts(&[], Output::Parts(vec![part("x", "y")]), json!([{"name": "x", "result": "y"}]))]
#[case::as_a_map(&[("return_data_as_map", "true")], text("a"), json!([{"name": "t.output", "dataAsMap": {"output": "a"}}]))]
#[case::as_a_map_of_json(&[("return_data_as_map", "true")], text(r#"{"a":1}"#), json!([{"name": "t.output", "dataAsMap": {"output": {"a": 1}}}]))]
#[case::a_number_is_a_text(&[("return_data_as_map", "true")], text("1"), json!([{"name": "t.output", "dataAsMap": {"output": "1"}}]))]
fn one_of_many_outputs(
    #[case] asked: &[(&str, &str)],
    #[case] output: Output,
    #[case] found: Value,
) {
    assert_eq!(Value::from(output.named("t", &params(asked))), found);
}
