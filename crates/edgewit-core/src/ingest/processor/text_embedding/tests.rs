//! Which texts get vectors, and where these go. A text is embedded as its length. The documents and errors are those of
//! OpenSearch 3.10.1, unless a test says something else.

use rstest::rstest;

use super::super::tests::{document, refusal, run as run_alone};
use super::*;
use crate::ingest::{Pipeline, Stores, models::Models, processor::Target};

fn vector(text: &str) -> Value {
    json!([text.len(), 0.5])
}

/// `source` after `text_embedding` with `options`, and the texts of each request.
fn embedded_in(
    target: Option<&dyn Target>,
    options: &Value,
    source: &Value,
) -> Result<(Value, Vec<Vec<String>>), String> {
    let mut options = options.clone();
    options["model_id"] = json!("m");
    let pipeline = json!({"processors": [{"text_embedding": options}]});
    let pipeline = Pipeline::parse("p", &pipeline, &Stores::default()).unwrap();
    let lookup = |_: &str| None;
    let mut models = Models::default();
    let mut asked = Vec::new();
    loop {
        let mut doc = document(source);
        let mut env = Env {
            models: Some(&mut models),
            target,
            ..Env::new(&lookup)
        };
        let ran = pipeline.run("p", &mut doc, &mut env);
        if !models.take_wait() {
            ran.map_err(|failure| failure.reason)?;
            let mut ctx = doc.ctx().clone();
            ctx.retain(|name, _| !name.starts_with('_'));
            return Ok((Value::Object(ctx), asked));
        }
        for request in models.requests() {
            asked.push(request.texts.clone());
            let vectors = request.texts.iter().map(|text| vector(text)).collect();
            models.answer(request, Ok(vectors));
        }
    }
}

fn embedded(map: &Value, source: &Value) -> Result<Value, String> {
    embedded_in(None, &json!({"field_map": map}), source).map(|(document, _)| document)
}

#[rstest]
#[case::text(json!({"a": "v"}), json!({"a": "hello"}), json!({"a": "hello", "v": [5, 0.5]}))]
#[case::empty(json!({"a": "v"}), json!({"a": ""}), json!({"a": ""}))]
#[case::blank(json!({"a": "v"}), json!({"a": "  "}), json!({"a": "  "}))]
#[case::missing(json!({"a": "v"}), json!({"b": 1}), json!({"b": 1}))]
#[case::null(json!({"a": "v"}), json!({"a": null}), json!({"a": null}))]
#[case::list(json!({"a": "v"}), json!({"a": ["x", ""]}), json!({"a": ["x", ""], "v": [{"knn": [1, 0.5]}, {"knn": [0, 0.5]}]}))]
#[case::two_fields(json!({"a": "v", "b": "w"}), json!({"a": "x", "b": "yy"}), json!({"a": "x", "b": "yy", "v": [1, 0.5], "w": [2, 0.5]}))]
#[case::same_target(json!({"a": "v", "b": "v"}), json!({"a": "x", "b": "yy"}), json!({"a": "x", "b": "yy", "v": [2, 0.5]}))]
#[case::replaced(json!({"a": "v"}), json!({"a": "x", "v": [9, 9]}), json!({"a": "x", "v": [1, 0.5]}))]
#[case::object(json!({"a": {"b": "v"}}), json!({"a": {"b": "x"}}), json!({"a": {"b": "x", "v": [1, 0.5]}}))]
#[case::object_by_dots(json!({"a.b": "v"}), json!({"a": {"b": "x"}}), json!({"a": {"b": "x", "v": [1, 0.5]}}))]
#[case::document_with_dots(json!({"a": {"b": "v"}}), json!({"a.b": "x"}), json!({"a": {"b": "x", "v": [1, 0.5]}}))]
#[case::objects(json!({"a": {"b": "v"}}), json!({"a": [{"b": "x"}, {"b": ""}, {"b": "zz"}, {"c": 1}]}), json!({"a": [{"b": "x", "v": [1, 0.5]}, {"b": ""}, {"b": "zz", "v": [2, 0.5]}, {"c": 1}]}))]
#[case::deep(json!({"a": {"b": {"c": "v"}, "d": "w"}}), json!({"a": [{"b": {"c": "x"}, "d": "yy"}]}), json!({"a": [{"b": {"c": "x", "v": [1, 0.5]}, "d": "yy", "w": [2, 0.5]}]}))]
#[case::target_by_dots(json!({"a": "v.w"}), json!({"a": "x", "v": {"x": 1}}), json!({"a": "x", "v": {"x": 1, "w": [1, 0.5]}}))]
#[case::text_for_object(json!({"a": {"b": "v"}}), json!({"a": "x"}), json!({"a": "x"}))]
// OpenSearch fails on the next two, and names the field `v.w` in the third.
#[case::list_in_objects(json!({"a": {"b": "v"}}), json!({"a": [{"b": ["x", "yy"]}]}), json!({"a": [{"b": ["x", "yy"], "v": [{"knn": [1, 0.5]}, {"knn": [2, 0.5]}]}]}))]
#[case::objects_in_objects(json!({"a": {"b": {"c": "v"}}}), json!({"a": [{"b": [{"c": "x"}]}]}), json!({"a": [{"b": [{"c": "x", "v": [1, 0.5]}]}]}))]
#[case::target_by_dots_in_objects(json!({"a": {"b": "v.w"}}), json!({"a": [{"b": "x"}]}), json!({"a": [{"b": "x", "v": {"w": [1, 0.5]}}]}))]
// A field that is read after it was written: both vectors are of the old texts.
#[case::chained(json!({"a": "b", "b": "c"}), json!({"a": "x", "b": "yy"}), json!({"a": "x", "b": [1, 0.5], "c": [2, 0.5]}))]
fn a_text_gets_its_vector(#[case] map: Value, #[case] source: Value, #[case] expected: Value) {
    assert_eq!(embedded(&map, &source).unwrap(), expected);
}

#[rstest]
#[case::number(json!({"a": 1}), "map type field [a] is neither string nor nested type, cannot process it")]
#[case::target(json!({"a": "x", "v": 1}), "field [v] of [v.w] is of type [java.lang.Integer], not an object")]
#[case::dots(json!({"a": "x", "b..c": 1}), "Field name 'b..c' contains invalid dot usage")]
fn a_document_that_does_not_fit_is_refused(#[case] source: Value, #[case] expected: &str) {
    assert_eq!(
        embedded(&json!({"a": "v.w"}), &source).unwrap_err(),
        expected
    );
}

#[test]
fn a_model_is_asked_once_for_all_texts_of_a_document() {
    let options = json!({"field_map": {"a": "v", "b": "w"}});
    let source = json!({"a": ["x", "yy"], "b": "x"});
    let (_, asked) = embedded_in(None, &options, &source).unwrap();
    assert_eq!(asked, [["x", "yy"]]);
}

#[test]
fn without_a_model_only_a_document_without_texts_passes() {
    let processor = json!({"text_embedding": {"model_id": "m", "field_map": {"a": "v"}}});
    assert_eq!(
        run_alone(&processor, &json!({"b": 1})).unwrap(),
        json!({"b": 1})
    );
    let refused = run_alone(&processor, &json!({"a": "x"})).unwrap_err();
    assert_eq!(refused, "no model can be asked here");
}

/// The document `1` of `logs` as it is stored.
struct Stored(Value);

impl Target for Stored {
    fn stored(&self, index: &str, id: &str, _: Option<&str>) -> Option<Map<String, Value>> {
        assert_eq!((index, id), ("logs", "1"));
        self.0.as_object().cloned()
    }

    fn by_number(&self, _: &str) -> Vec<String> {
        Vec::new()
    }

    fn max_tokens(&self, _: &str) -> usize {
        0
    }
}

#[rstest]
#[case::same(json!({"a": "x"}), json!({"a": "x", "v": {"w": [7]}}), json!([7]), &[])]
#[case::changed(json!({"a": "yy"}), json!({"a": "x", "v": {"w": [7]}}), json!([2, 0.5]), &["yy"])]
#[case::without_vector(json!({"a": "x"}), json!({"a": "x"}), json!([1, 0.5]), &["x"])]
#[case::by_dots(json!({"a": "x"}), json!({"a": "x", "v.w": [7]}), json!([7]), &[])]
#[case::list(json!({"a": ["x", "yy"]}), json!({"a": ["zz", "x"], "v": {"w": [{"knn": [6]}, {"knn": [7]}]}}), json!([{"knn": [7]}, {"knn": [2, 0.5]}]), &["yy"])]
#[case::list_that_does_not_match(json!({"a": ["x"]}), json!({"a": ["zz", "x"], "v": {"w": [{"knn": [7]}]}}), json!([{"knn": [1, 0.5]}]), &["x"])]
fn a_vector_of_the_same_text_is_used_again(
    #[case] source: Value,
    #[case] stored: Value,
    #[case] expected: Value,
    #[case] texts: &[&str],
) {
    let options = json!({"field_map": {"a": "v.w"}, "skip_existing": true});
    let stored = Stored(stored);
    let (document, asked) = embedded_in(Some(&stored), &options, &source).unwrap();
    assert_eq!(document["v"]["w"], expected);
    assert_eq!(asked.concat(), texts);
    // Unless the processor says so, all are made anew.
    let options = json!({"field_map": {"a": "v.w"}});
    let (_, asked) = embedded_in(Some(&stored), &options, &source).unwrap();
    assert!(!asked.is_empty());
}

#[test]
fn vectors_in_objects_are_used_again() {
    let options = json!({"field_map": {"a": {"b": "v"}, "o": {"b": "v"}}, "skip_existing": true});
    let stored = Stored(json!({"a": [{"b": "x", "v": [7]}], "o": {"b": "yy", "v": [8]}}));
    let source = json!({"a": {"b": "yy"}, "o": [{"b": "x"}]});
    let (document, asked) = embedded_in(Some(&stored), &options, &source).unwrap();
    assert_eq!(
        document,
        json!({"a": {"b": "yy", "v": [8]}, "o": [{"b": "x", "v": [7]}]})
    );
    assert!(asked.is_empty());
}

const INVALID: &str = "java.lang.IllegalArgumentException: Unable to create the processor as field_map has invalid key or value";

#[rstest]
#[case::no_model(json!({"field_map": {"a": "v"}}), "[model_id] required property is missing")]
#[case::empty_model(json!({"model_id": " ", "field_map": {"a": "v"}}), "java.lang.IllegalArgumentException: model_id is null or empty, cannot process it")]
#[case::no_map(json!({"model_id": "m"}), "[field_map] required property is missing")]
#[case::empty_map(json!({"model_id": "m", "field_map": {}}), INVALID)]
#[case::empty_target(json!({"model_id": "m", "field_map": {"a": ""}}), INVALID)]
#[case::null_target(json!({"model_id": "m", "field_map": {"a": null}}), INVALID)]
#[case::empty_target_within(json!({"model_id": "m", "field_map": {"a": {"b": ""}}}), INVALID)]
#[case::wrong_name(json!({"model_id": "m", "field_map": {"a..b": "v"}}), INVALID)]
#[case::wrong_target(json!({"model_id": "m", "field_map": {"a": "v."}}), INVALID)]
#[case::batch(json!({"model_id": "m", "field_map": {"a": "v"}, "batch_size": 0}), "[batch_size] batch size must be a positive integer")]
fn wrong_options_are_refused(#[case] options: Value, #[case] expected: &str) {
    assert_eq!(refusal(&json!({"text_embedding": options})), expected);
}
