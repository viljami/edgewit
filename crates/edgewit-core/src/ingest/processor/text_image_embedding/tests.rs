//! What a model is asked about a text and an image, and where its vector goes. The documents and errors are those of
//! OpenSearch 3.10.1.

use rstest::rstest;

use super::super::tests::{document, refusal};
use super::*;
use crate::ingest::{Pipeline, Stores, models::Models, processor::Target};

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

/// `source` after the processor with `options`, and the bodies that the model got. It says `answer`.
fn embedded(
    options: &Value,
    source: &Value,
    stored: Option<&Stored>,
    answer: &Value,
) -> Result<(Value, Vec<Value>), String> {
    let mut options = options.clone();
    options["model_id"] = json!("m");
    options["embedding"] = json!("v.w");
    let pipeline = json!({"processors": [{"text_image_embedding": options}]});
    let pipeline = Pipeline::parse("p", &pipeline, &Stores::default()).unwrap();
    let lookup = |_: &str| None;
    let mut models = Models::default();
    let mut asked = Vec::new();
    loop {
        let mut doc = document(source);
        let mut env = Env {
            models: Some(&mut models),
            target: stored.map(|stored| stored as &dyn Target),
            ..Env::new(&lookup)
        };
        let ran = pipeline.run("p", &mut doc, &mut env);
        if !models.take_wait() {
            ran.map_err(|failure| failure.reason)?;
            let mut ctx = doc.ctx().clone();
            ctx.retain(|name, _| !name.starts_with('_'));
            return Ok((ctx.into(), asked));
        }
        for request in models.requests() {
            assert_eq!(request.model, "m");
            assert_eq!(request.wish, Wish::Answer("text_embedding".to_owned()));
            let bodies = request.texts.iter();
            asked.extend(bodies.map(|body| serde_json::from_str::<Value>(body).unwrap()));
            models.answer(request, Ok(vec![answer.clone()]));
        }
    }
}

fn vector() -> Value {
    json!({"inference_results": [{"output": [{"name": "sentence_embedding", "data": [1, 0.5]}]}]})
}

fn both() -> Value {
    json!({"field_map": {"text": "t", "image": "i"}})
}

#[rstest]
#[case::both(both(), json!({"t": "red", "i": "aGk="}), json!(["red", "aGk="]))]
#[case::text(both(), json!({"t": "red"}), json!(["red"]))]
#[case::image(both(), json!({"i": "aGk="}), json!([null, "aGk="]))]
#[case::text_only(json!({"field_map": {"text": "t"}}), json!({"t": "red", "i": "aGk="}), json!(["red"]))]
fn a_model_gets_the_text_and_the_image(
    #[case] options: Value,
    #[case] source: Value,
    #[case] docs: Value,
) {
    let (document, asked) = embedded(&options, &source, None, &vector()).unwrap();
    let mut expected = source;
    expected["v"] = json!({"w": [1, 0.5]});
    assert_eq!(document, expected);
    let body = json!({"text_docs": docs, "return_number": true, "target_response": ["sentence_embedding"],
        "parameters": {"content_type": "passage"}});
    assert_eq!(asked, [body]);
}

#[test]
fn a_document_without_either_passes() {
    let source = json!({"x": 1});
    let (document, asked) = embedded(&both(), &source, None, &vector()).unwrap();
    assert_eq!(document, source);
    assert!(asked.is_empty());
}

#[rstest]
#[case::null(json!({"t": null}), "Unsupported format of the field in the document, t value must be a non-empty string. Currently it is null")]
#[case::blank(json!({"t": " "}), "Unsupported format of the field in the document, t value must be a non-empty string. Currently it is ' '. Type is class java.lang.String")]
#[case::number(json!({"t": "red", "i": 5}), "Unsupported format of the field in the document, i value must be a non-empty string. Currently it is '5'. Type is class java.lang.Integer")]
fn a_field_that_is_no_text_is_refused(#[case] source: Value, #[case] why: &str) {
    let refused = embedded(&both(), &source, None, &vector()).unwrap_err();
    assert_eq!(refused, why);
}

#[test]
fn an_answer_without_a_vector_is_refused() {
    let answer = json!({"inference_results": [{"output": [{"dataAsMap": {}}]}]});
    let refused = embedded(&both(), &json!({"t": "red"}), None, &answer).unwrap_err();
    assert!(
        refused.starts_with("the model's answer has no vector"),
        "{refused}"
    );
}

#[rstest]
#[case::same(json!({"t": "red", "i": "aGk=", "v": {"w": [7]}}), true)]
#[case::other_text(json!({"t": "blue", "i": "aGk=", "v": {"w": [7]}}), false)]
#[case::other_image(json!({"t": "red", "i": "eA==", "v": {"w": [7]}}), false)]
#[case::no_image_before(json!({"t": "red", "v": {"w": [7]}}), false)]
#[case::no_vector(json!({"t": "red", "i": "aGk="}), false)]
fn a_vector_of_the_same_input_is_used_again(#[case] stored: Value, #[case] is_kept: bool) {
    let stored = Stored(stored);
    let source = json!({"t": "red", "i": "aGk="});
    let mut options = both();
    let of = |options: &Value| embedded(options, &source, Some(&stored), &vector()).unwrap();
    assert_eq!(of(&options).1.len(), 1);
    options["skip_existing"] = json!(true);
    let (document, asked) = of(&options);
    let expected = if is_kept { json!([7]) } else { json!([1, 0.5]) };
    assert_eq!(document["v"]["w"], expected);
    assert_eq!(asked.is_empty(), is_kept);
}

const INVALID: &str = "java.lang.IllegalArgumentException: Unable to create the TextImageEmbedding processor as field_map has \
                       invalid key or value";

#[rstest]
#[case::no_model(json!({"embedding": "v", "field_map": {"text": "t"}}), "[model_id] required property is missing")]
#[case::no_target(json!({"model_id": "m", "field_map": {"text": "t"}}), "[embedding] required property is missing")]
#[case::no_map(json!({"model_id": "m", "embedding": "v"}), "[field_map] required property is missing")]
#[case::blank_model(json!({"model_id": " ", "embedding": "v", "field_map": {"text": "t"}}), "java.lang.IllegalArgumentException: model_id is null or empty, can not process it")]
#[case::empty_map(json!({"model_id": "m", "embedding": "v", "field_map": {}}), INVALID)]
#[case::blank_name(json!({"model_id": "m", "embedding": "v", "field_map": {" ": "t"}}), INVALID)]
#[case::null(json!({"model_id": "m", "embedding": "v", "field_map": {"text": null}}), INVALID)]
#[case::other_name(json!({"model_id": "m", "embedding": "v", "field_map": {"text": "t", "sound": "s"}}), "java.lang.IllegalArgumentException: Unable to create the TextImageEmbedding processor with provided field name(s). Following names are supported [text,image]")]
#[case::other_option(json!({"model_id": "m", "embedding": "v", "field_map": {"text": "t"}, "batch_size": 2}), "processor [text_image_embedding] doesn't support one or more provided configuration parameters [batch_size]")]
fn wrong_options_are_refused(#[case] options: Value, #[case] expected: &str) {
    assert_eq!(refusal(&json!({"text_image_embedding": options})), expected);
}
