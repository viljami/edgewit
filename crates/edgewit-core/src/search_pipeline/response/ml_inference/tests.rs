//! What the hits have after the processor, as in OpenSearch 3.10.1, unless a test says something else.

use rstest::rstest;

use super::*;
use crate::{
    inference::tests::{answer, options},
    ingest::models::Models,
    search_pipeline::{Pipeline, State, Watch},
};

/// The answer with hits that have these sources after `ml_inference` with these options, for a search for `q` in `t`.
fn all_after(given: &Value, sources: &[Value]) -> Result<Value, String> {
    let pipeline = json!({"response_processors": [{"ml_inference": options(given)}]});
    let pipeline = Pipeline::parse("p", &pipeline, None).map_err(|refused| refused.reason)?;
    let search = json!({"query": {"term": {"t": "q"}}});
    let hits: Vec<Value> = sources
        .iter()
        .map(|source| match source {
            Value::Null => json!({"_id": "x"}),
            source => json!({"_source": source}),
        })
        .collect();
    let mut found = json!({"hits": {"hits": hits}});
    let mut models = Models::default();
    let state = State::default();
    let mut at = Some(0);
    while let Some(from) = at {
        let mut context = Context {
            state: &state,
            search: search.as_object().unwrap(),
            models: &mut models,
            used: &mut Vec::new(),
            watch: &mut Watch::default(),
        };
        let ran = pipeline.after(&mut found, &mut context, from);
        at = ran.map_err(|failure| failure.reason)?;
        answer(&mut models);
    }
    Ok(found)
}

/// The sources of [`all_after`].
fn after(given: &Value, sources: &[Value]) -> Result<Value, String> {
    let all = all_after(given, sources)?;
    let hits = all["hits"]["hits"].as_array().unwrap().iter();
    Ok(hits.map(|hit| hit["_source"].clone()).collect())
}

fn maps(input: &Value, output: &Value) -> Value {
    json!({"input_map": [input], "output_map": [output]})
}

#[test]
fn a_list_as_long_as_the_hits_gives_each_its_own() {
    let given = maps(&json!({"i": "t"}), &json!({"n": "got.i", "q.r": "got"}));
    let expected = json!([
        {"t": "a", "n": "a", "q.r": {"i": ["a", "b"]}},
        {"t": "b", "n": "b", "q.r": {"i": ["a", "b"]}},
    ]);
    assert_eq!(
        after(&given, &[json!({"t": "a"}), json!({"t": "b"})]).unwrap(),
        expected
    );
}

#[test]
fn one_to_one_asks_about_each_hit() {
    let mut given = maps(&json!({"i": "t"}), &json!({"n": "got.i"}));
    given["one_to_one"] = json!(true);
    let sources = [json!({"t": "a"}), json!({"t": ["b"]})];
    let expected = json!([{"t": "a", "n": "a"}, {"t": ["b"], "n": ["b"]}]);
    assert_eq!(after(&given, &sources).unwrap(), expected);
    let all = all_after(&given, &sources).unwrap();
    assert_eq!(all["profile"], json!({"shards": []}));
}

#[rstest]
#[case::path("_request.query.term.t.value")]
#[case::from_the_root("$._request.query.term.t.value")]
fn a_part_of_the_search_goes_to_the_model_once(#[case] path: &str) {
    let given = maps(&json!({"i": "t", "j": path}), &json!({"n": "got"}));
    let expected = json!([
        {"t": "a", "n": {"i": ["a", "b"], "j": "q"}},
        {"t": "b", "n": {"i": ["a", "b"], "j": "q"}},
    ]);
    assert_eq!(
        after(&given, &[json!({"t": "a"}), json!({"t": "b"})]).unwrap(),
        expected
    );
}

#[test]
fn a_hit_without_a_required_field_is_left_out_when_that_is_ignored() {
    let mut given = maps(&json!({"i": "m"}), &json!({"n": "got.i"}));
    let sources = [json!({"t": 1}), json!({"m": "x"}), json!({"m": "y"})];
    let refused = after(&given, &sources).unwrap_err();
    let expected = r#"cannot find all required input fields: [m] in hit:{"_source":{"t":1}} and query body:{"query":{"term":{"t":{"value":"q"}}}}"#;
    assert_eq!(refused, expected);
    given["ignore_missing"] = json!(true);
    let expected = json!([{"t": 1}, {"m": "x", "n": "x"}, {"m": "y", "n": "y"}]);
    assert_eq!(after(&given, &sources).unwrap(), expected);
}

#[test]
fn a_part_of_the_search_that_is_missing_is_refused_unless_that_is_ignored() {
    let mut given = maps(
        &json!({"i": "t", "j": "_request.size"}),
        &json!({"n": "got"}),
    );
    let refused = after(&given, &[json!({"t": "a"})]).unwrap_err();
    let expected = r#"Missing required input field in query body. input_map: [t, _request.size], query body:{"query":{"term":{"t":{"value":"q"}}}}"#;
    assert_eq!(refused, expected);
    given["model_config"] = json!({"size": "s"});
    let expected = json!([{"t": "a", "n": {"i": ["a"], "size": "s"}}]);
    assert_eq!(after(&given, &[json!({"t": "a"})]).unwrap(), expected);
    given["model_config"] = json!({});
    given["ignore_missing"] = json!(true);
    let expected = json!([{"t": "a", "n": {"i": ["a"]}}]);
    assert_eq!(after(&given, &[json!({"t": "a"})]).unwrap(), expected);
}

#[test]
fn optional_fields_and_those_that_the_config_names_may_be_missing() {
    let given = json!({
        "input_map": [{"i": "t", "c": "c"}], "optional_input_map": [{"j": "m"}],
        "output_map": [{"n": "got"}], "model_config": {"c": "k"}, "one_to_one": true,
    });
    let expected = json!([
        {"t": "a", "n": {"c": "k", "i": "a"}},
        {"t": "b", "m": "x", "n": {"c": "k", "i": "b", "j": "x"}},
    ]);
    let sources = [json!({"t": "a"}), json!({"t": "b", "m": "x"})];
    assert_eq!(after(&given, &sources).unwrap(), expected);
}

#[test]
fn a_field_that_is_there_changes_only_with_override() {
    let mut given = maps(&json!({"i": "t"}), &json!({"o": "got.i"}));
    let sources = [json!({"t": "a", "o": 1}), json!({"t": "b"})];
    let expected = json!([{"t": "a", "o": 1}, {"t": "b", "o": "b"}]);
    assert_eq!(after(&given, &sources).unwrap(), expected);
    given["override"] = json!(true);
    let expected = json!([{"t": "a", "o": "a"}, {"t": "b", "o": "b"}]);
    assert_eq!(after(&given, &sources).unwrap(), expected);
}

#[test]
fn ext_gets_what_is_said_of_all_hits() {
    let given = json!({
        "input_map": [{"i": "t"}, {"i": "t"}],
        "output_map": [{"ext.ml_inference.all": "got.i"}, {"ext.ml_inference.more": "got", "n": "got.i"}],
    });
    let all = all_after(&given, &[json!({"t": "a"})]).unwrap();
    let extra = json!({"ml_inference": {"all": ["a"], "more": {"i": ["a"]}}});
    assert_eq!(all["ext"], extra);
    assert_eq!(
        all["hits"]["hits"],
        json!([{"_source": {"t": "a", "n": "a"}}])
    );
    let mut given = maps(
        &json!({"i": "t"}),
        &json!({"ext.ml_inference.all": "got.i"}),
    );
    given["one_to_one"] = json!(true);
    let refused = after(&given, &[json!({"t": "a"})]).unwrap_err();
    let expected =
        "Write model response to search extension does not support when one_to_one is true.";
    assert_eq!(refused, expected);
}

#[test]
fn without_maps_every_field_goes_to_the_model_and_the_whole_answer_is_kept() {
    let expected = json!([{"t": "a", "inference_results": {"got": {"t": ["a"]}}}]);
    assert_eq!(after(&json!({}), &[json!({"t": "a"})]).unwrap(), expected);
}

#[test]
fn hits_without_a_source_get_nothing() {
    let given = json!({"optional_input_map": [{"i": "t"}], "output_map": [{"n": "got.z"}]});
    assert_eq!(after(&given, &[Value::Null]).unwrap(), json!([null]));
}

#[test]
fn nobody_is_asked_about_no_hits() {
    let given = json!({"model_id": "broken"});
    assert_eq!(after(&given, &[]).unwrap(), json!([]));
    assert_eq!(
        after(&given, &[json!({"t": 1})]).unwrap_err(),
        "no such key"
    );
}
