//! What a document has after the processor. The documents and errors are those of OpenSearch 3.10.1, unless a test says
//! something else.

use rstest::rstest;
use serde_json::json;

use super::super::tests::document;
use super::*;
use crate::{
    inference::tests::{answer, options},
    ingest::{Pipeline, geo::Databases, models::Models},
};

/// `source` after `ml_inference` with these options.
fn after(given: &Value, source: &Value) -> Result<Value, String> {
    let pipeline = json!({"processors": [{"ml_inference": options(given)}]});
    let pipeline = Pipeline::parse("p", &pipeline, &Databases::default()).unwrap();
    let lookup = |_: &str| None;
    let mut models = Models::default();
    loop {
        let mut doc = document(source);
        let mut env = Env {
            models: Some(&mut models),
            ..Env::new(&lookup)
        };
        let ran = pipeline.run("p", &mut doc, &mut env);
        if !models.take_wait() {
            ran.map_err(|failure| failure.reason)?;
            let mut ctx = doc.ctx().clone();
            ctx.retain(|name, _| !name.starts_with('_'));
            return Ok(Value::Object(ctx));
        }
        answer(&mut models);
    }
}

fn maps(input: &Value, output: &Value) -> Value {
    json!({"input_map": [input], "output_map": [output]})
}

#[rstest]
#[case::text(json!({"i": "t"}), json!({"o": "got.i"}), json!({"t": "a \"b\""}), json!({"t": "a \"b\"", "o": "a \"b\""}))]
#[case::object(json!({"i": "t"}), json!({"o": "got.i"}), json!({"t": {"k": [1.5]}}), json!({"t": {"k": [1.5]}, "o": {"k": [1.5]}}))]
#[case::null(json!({"i": "t"}), json!({"o": "got.i"}), json!({"t": null}), json!({"t": null, "o": null}))]
#[case::place(json!({"i": "a.1.t"}), json!({"o": "got.i"}), json!({"a": [{"t": "x"}, {"t": "y"}]}), json!({"a": [{"t": "x"}, {"t": "y"}], "o": "y"}))]
#[case::every(json!({"i": "a.*.t"}), json!({"o": "got.i"}), json!({"a": [{"t": "x"}, {}]}), json!({"a": [{"t": "x"}, {}], "o": ["x", null]}))]
#[case::one_for_each(json!({"i": "a.*.t"}), json!({"a.*.e": "got.i"}), json!({"a": [{"t": "x"}, {"t": "y"}]}), json!({"a": [{"t": "x", "e": "x"}, {"t": "y", "e": "y"}]}))]
#[case::only_one(json!({"i": "a.*.t"}), json!({"a.*.e": "got.i"}), json!({"a": [{"t": "x"}]}), json!({"a": [{"t": "x", "e": ["x"]}]}))]
#[case::some_there(json!({"i": "a.*.t"}), json!({"a.*.e": "got.i"}), json!({"a": [{"t": "x", "e": 1}, {"t": "y"}]}), json!({"a": [{"t": "x", "e": "x"}, {"t": "y", "e": "y"}]}))]
#[case::all_there(json!({"i": "a.*.t"}), json!({"a.*.e": "got.i"}), json!({"a": [{"t": "x", "e": 1}]}), json!({"a": [{"t": "x", "e": 1}]}))]
#[case::new_object(json!({"i": "t"}), json!({"q.r": "got.i"}), json!({"t": "a"}), json!({"t": "a", "q": {"r": "a"}}))]
#[case::from_the_root(json!({"i": "$.t"}), json!({"$.q.r": "got.i"}), json!({"t": "a", "q": {}}), json!({"t": "a", "q": {"r": "a"}}))]
#[case::nothing_around(json!({"i": "t"}), json!({"x.y.z": "got.i"}), json!({"t": "a"}), json!({"t": "a"}))]
#[case::there(json!({"i": "t"}), json!({"o": "got.i", "p": "got.i"}), json!({"t": "a", "o": null}), json!({"t": "a", "o": null, "p": "a"}))]
fn fields_go_to_the_model_and_its_answer_comes_back(
    #[case] input: Value,
    #[case] output: Value,
    #[case] source: Value,
    #[case] expected: Value,
) {
    assert_eq!(after(&maps(&input, &output), &source).unwrap(), expected);
}

#[test]
fn vectors_go_into_the_objects_that_their_texts_are_in() {
    let mut given = maps(&json!({"i": "a.*.t"}), &json!({"a.*.e": "x"}));
    given["model_id"] = json!("sizes");
    let source = json!({"a": [{"t": "x"}, {"t": "yyy"}]});
    let expected = json!({"a": [{"t": "x", "e": [1.0, 0.5]}, {"t": "yyy", "e": [3.0, 0.5]}]});
    assert_eq!(after(&given, &source).unwrap(), expected);
}

#[test]
fn a_field_that_is_there_changes_only_with_override() {
    let mut given = maps(&json!({"i": "t"}), &json!({"o": "got.i"}));
    let source = json!({"t": "a", "o": 1});
    assert_eq!(after(&given, &source).unwrap(), source);
    given["override"] = json!(true);
    assert_eq!(after(&given, &source).unwrap(), json!({"t": "a", "o": "a"}));
}

#[test]
fn each_map_is_a_question_of_its_own() {
    let given = json!({
        "input_map": [{"i": "t"}, {"i": "u"}], "output_map": [{"o": "got.i"}, {"p": "got.i"}],
    });
    let source = json!({"t": "a", "u": "b"});
    let expected = json!({"t": "a", "u": "b", "o": "a", "p": "b"});
    assert_eq!(after(&given, &source).unwrap(), expected);
}

#[test]
fn without_an_output_map_the_whole_answer_is_kept() {
    let source = json!({"t": "a"});
    let expected = json!({"t": "a", "inference_results": {"got": {"i": "a"}}});
    let given = json!({"input_map": [{"i": "t"}]});
    assert_eq!(after(&given, &source).unwrap(), expected);
}

#[test]
fn without_an_input_map_every_field_goes_to_the_model() {
    let after = after(&json!({}), &json!({"t": "a", "n": 1})).unwrap();
    let got = &after["inference_results"]["got"];
    assert_eq!((&got["t"], &got["n"]), (&json!("a"), &json!(1)));
}

#[rstest]
#[case::missing(json!({"i": "t"}), json!({"o": "got.i"}), json!({}), "Cannot find field name defined from input map: t")]
#[case::null_on_the_way(json!({"i": "a.*.t"}), json!({"o": "got.i"}), json!({"a": []}), "Cannot find field name defined from input map: a.*.t")]
#[case::part(json!({"i": "t"}), json!({"o": "got.z"}), json!({"t": "a"}), "An unexpected error occurred: model inference output cannot find field name: got.z")]
#[case::no_list(json!({"i": "t"}), json!({"a.*.e": "got.i"}), json!({"t": "a", "a": [{}, {}]}), "Model output is not an array, cannot assign to array in documents.")]
#[case::other_size(json!({"i": "t"}), json!({"a.*.e": "got.i"}), json!({"t": [1], "a": [{}, {}]}), "the prediction field: got.i is an array in size of 1 but the document field array from field a.*.e is in size of 2")]
fn what_does_not_fit_is_refused(
    #[case] input: Value,
    #[case] output: Value,
    #[case] source: Value,
    #[case] reason: &str,
) {
    let refused = after(&maps(&input, &output), &source).unwrap_err();
    assert_eq!(refused, reason);
}

#[test]
fn a_missing_field_can_be_ignored() {
    let mut given = maps(&json!({"i": "t", "j": "u"}), &json!({"o": "got"}));
    given["ignore_missing"] = json!(true);
    let expected = json!({"t": "a", "o": {"i": "a"}});
    assert_eq!(after(&given, &json!({"t": "a"})).unwrap(), expected);
}

#[test]
fn a_model_that_fails_fails_the_document_unless_that_is_ignored() {
    let mut given = maps(&json!({"i": "t"}), &json!({"o": "got.i"}));
    given["model_id"] = json!("broken");
    let source = json!({"t": "a"});
    assert_eq!(after(&given, &source).unwrap_err(), "no such key");
    given["ignore_failure"] = json!(true);
    assert_eq!(after(&given, &source).unwrap(), source);
}
