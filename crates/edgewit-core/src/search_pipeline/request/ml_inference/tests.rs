//! What a search is after the processor, as in OpenSearch 3.10.1, unless a test says something else.

use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{
    inference::tests::{answer, options},
    search_pipeline::Pipeline,
};

/// `search` after `ml_inference` with these options.
fn after(given: &Value, search: &Value) -> Result<Value, String> {
    let pipeline = json!({"request_processors": [{"ml_inference": options(given)}]});
    let pipeline = Pipeline::parse("p", &pipeline, None).map_err(|refused| refused.reason)?;
    let mut search = search.as_object().unwrap().clone();
    let mut state = State::default();
    let mut at = Some(0);
    while let Some(from) = at {
        let ran = pipeline.before(&mut search, &mut state, from);
        at = ran.map_err(|failure| failure.reason)?;
        answer(&mut state.models);
    }
    Ok(Value::Object(search))
}

fn maps(input: &Value, output: &Value) -> Value {
    json!({"input_map": [input], "output_map": [output], "model_config": {"c": "b"}})
}

fn term(value: &str) -> Value {
    json!({"query": {"term": {"t": {"value": value}}}})
}

#[rstest]
#[case::path("query.term.t.value")]
#[case::from_the_root("$.query.term.t.value")]
fn a_value_of_the_query_is_replaced(#[case] path: &str) {
    let given = maps(&json!({"i": path}), &json!({path: "got.c"}));
    assert_eq!(after(&given, &term("a")).unwrap(), term("b"));
    let short = json!({"query": {"term": {"t": "a"}}});
    assert_eq!(after(&given, &short).unwrap(), term("b"));
}

#[rstest]
#[case::there(json!({"size": 1}), json!({"size": "b"}))]
#[case::not_there(json!({"from": 1}), json!({"from": 1}))]
fn only_what_the_search_has_is_replaced(#[case] search: Value, #[case] expected: Value) {
    let given = json!({
        "optional_input_map": [{"i": "x"}], "output_map": [{"size": "got.c"}], "model_config": {"c": "b"},
    });
    assert_eq!(after(&given, &search).unwrap(), expected);
}

#[test]
fn what_goes_to_ext_need_not_be_there() {
    let given = maps(
        &json!({"i": "query.term.t.value"}),
        &json!({"ext.ml_inference.x": "got.i"}),
    );
    let mut expected = term("a");
    expected["ext"] = json!({"ml_inference": {"x": "a"}});
    assert_eq!(after(&given, &term("a")).unwrap(), expected);
}

#[rstest]
#[case::text(json!({"w": "got.i"}), r#"{"query": {"match": {"t": "${w} ${u}"}}, "size": 1}"#, json!({"query": {"match": {"t": "a ${u}"}}, "size": 1}))]
#[case::object(json!({"w": "got"}), r#"{"ext": ${w}}"#, json!({"ext": {"c": "b", "i": "a"}}))]
#[case::numbers(json!({"w": "v"}), r#"{"v": ${w}}"#, json!({"v": [1.0, 0.5]}))]
fn a_template_takes_the_place_of_the_search(
    #[case] output: Value,
    #[case] template: &str,
    #[case] expected: Value,
) {
    let mut given = maps(&json!({"i": "query.term.t.value"}), &output);
    given["query_template"] = json!(template);
    let mut search = term("a");
    if output["w"] == "v" {
        given["model_id"] = json!("sizes");
        given["output_map"] = json!([{"w": "x"}]);
        search["query"]["term"]["t"]["value"] = json!(["a"]);
    }
    assert_eq!(after(&given, &search).unwrap(), expected);
}

#[test]
fn a_template_that_makes_no_json_is_refused() {
    let mut given = maps(&json!({"i": "query.term.t.value"}), &json!({"w": "got.i"}));
    given["query_template"] = json!("{\"que");
    assert!(after(&given, &term("a")).is_err());
}

/// OpenSearch keeps only what one of them says.
#[test]
fn several_questions_change_one_search() {
    let given = json!({
        "input_map": [{"i": "query.term.t.value"}, {"i": "size"}],
        "output_map": [{"size": "got.i"}, {"query.term.t.value": "got.i"}],
    });
    let mut search = term("a");
    search["size"] = json!(2);
    let mut expected = json!({"query": {"term": {"t": {"value": 2}}}});
    expected["size"] = json!("a");
    assert_eq!(after(&given, &search).unwrap(), expected);
}

#[rstest]
#[case::input(json!({"i": "query.term.z.value"}), json!({"query.term.t.value": "got.i"}), "query.term.z.value")]
#[case::output(json!({"i": "query.term.t.value"}), json!({"query.term.z.value": "got.i"}), "query.term.z.value")]
#[case::output_from_the_root(json!({"i": "query.term.t.value"}), json!({"$.query.x": "got.i"}), "$.query.x")]
fn a_path_that_leads_nowhere_is_refused_unless_that_is_ignored(
    #[case] input: Value,
    #[case] output: Value,
    #[case] path: &str,
) {
    let mut given = maps(&input, &output);
    let expected = format!("cannot find field: {path} in query string: {}", term("a"));
    assert_eq!(after(&given, &term("a")).unwrap_err(), expected);
    given["ignore_missing"] = json!(true);
    assert_eq!(after(&given, &term("a")).unwrap(), term("a"));
}

#[test]
fn optional_paths_need_not_lead_anywhere() {
    let given = json!({
        "input_map": [{"i": "query.term.t.value"}], "optional_input_map": [{"j": "query.x"}],
        "optional_output_map": [{"query.term.t.value": "got", "query.x": "got.i"}],
    });
    let expected = json!({"query": {"term": {"t": {"value": {"i": "a"}}}}});
    assert_eq!(after(&given, &term("a")).unwrap(), expected);
}

#[rstest]
#[case::no_input(json!({"output_map": [{"a": "b"}]}), "input_map")]
#[case::no_output(json!({"input_map": [{"a": "b"}]}), "output_map")]
fn it_has_to_ask_and_to_use_the_answer(#[case] given: Value, #[case] map: &str) {
    let expected = format!(
        "Please provide at least one non-empty {map} or optional_{map} for ML Inference Search Request Processor"
    );
    assert_eq!(after(&given, &term("a")).unwrap_err(), expected);
}

#[test]
fn a_model_that_fails_fails_the_search_unless_that_is_ignored() {
    let mut given = maps(
        &json!({"i": "query.term.t.value"}),
        &json!({"query.term.t.value": "got.c"}),
    );
    given["model_id"] = json!("broken");
    assert_eq!(after(&given, &term("a")).unwrap_err(), "no such key");
    given["ignore_failure"] = json!(true);
    assert_eq!(after(&given, &term("a")).unwrap(), term("a"));
}

#[rstest]
#[case::asks(json!([{"ml_inference": {"model_id": "m", "input_map": [{"a": "b"}], "output_map": [{"a": "b"}]}}]), true)]
#[case::does_not(json!([{"oversample": {"sample_factor": 2}}]), false)]
fn a_pipeline_knows_whether_a_model_makes_its_search(
    #[case] processors: Value,
    #[case] expected: bool,
) {
    let pipeline = Pipeline::parse("p", &json!({"request_processors": processors}), None).unwrap();
    assert_eq!(pipeline.asks_first(), expected);
}
