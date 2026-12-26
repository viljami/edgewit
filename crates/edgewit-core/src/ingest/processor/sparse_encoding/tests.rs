//! What a text gets from a sparse model. A word is found with the number of its letters. The errors are those of
//! OpenSearch 3.10.1. What is the same as for vectors is in the tests of `text_embedding`.

use rstest::rstest;
use serde_json::{Map, Value, json};

use super::super::tests::{document, refusal};
use crate::ingest::{
    Pipeline,
    geo::Databases,
    models::{Models, Wish},
    processor::{Env, Target},
};

/// `source` after `sparse_encoding` with `options`, and how many texts the model got.
fn encoded(options: &Value, source: &Value, target: Option<&dyn Target>) -> (Value, usize) {
    let mut options = options.clone();
    options["model_id"] = json!("m");
    options["field_map"] = json!({"a": "w"});
    let pipeline = json!({"processors": [{"sparse_encoding": options}]});
    let pipeline = Pipeline::parse("p", &pipeline, &Databases::default()).unwrap();
    let lookup = |_: &str| None;
    let mut models = Models::default();
    let mut asked = 0;
    loop {
        let mut doc = document(source);
        let mut env = Env {
            models: Some(&mut models),
            target,
            ..Env::new(&lookup)
        };
        let ran = pipeline.run("p", &mut doc, &mut env);
        if !models.take_wait() {
            ran.unwrap();
            return (doc.ctx()["w"].clone(), asked);
        }
        for request in models.requests() {
            assert_eq!(request.wish, Wish::Words);
            asked += request.texts.len();
            let words = request.texts.iter().map(|text| {
                let words = text
                    .split(' ')
                    .map(|word| (word.to_owned(), json!(word.len())));
                words.collect::<Map<_, _>>().into()
            });
            let words = words.collect();
            models.answer(request, Ok(words));
        }
    }
}

#[rstest]
#[case::text(json!({}), json!("the smoke"), json!({"the": 3.0, "smoke": 5.0}))]
#[case::list(
    json!({}),
    json!(["a", "of a"]),
    json!([{"sparse_encoding": {"a": 1.0}}, {"sparse_encoding": {"of": 2.0, "a": 1.0}}])
)]
#[case::the_strongest(json!({"prune_type": "top_k", "prune_ratio": 1}), json!("the smoke"), json!({"smoke": 5.0}))]
#[case::a_share(json!({"prune_type": "max_ratio", "prune_ratio": "0.5"}), json!("a the smoke"), json!({"the": 3.0, "smoke": 5.0}))]
#[case::no_pruning(json!({"prune_type": "none"}), json!("a"), json!({"a": 1.0}))]
fn a_text_gets_its_words(#[case] options: Value, #[case] text: Value, #[case] words: Value) {
    assert_eq!(encoded(&options, &json!({"a": text}), None).0, words);
}

/// The document as it is stored.
struct Stored(Value);

impl Target for Stored {
    fn stored(&self, _: &str, _: &str, _: Option<&str>) -> Option<Map<String, Value>> {
        self.0.as_object().cloned()
    }

    fn max_tokens(&self, _: &str) -> usize {
        0
    }
}

#[rstest]
#[case::same(json!({"a": "of", "w": {"x": 7.0}}), json!({"x": 7.0}), 0)]
#[case::changed(json!({"a": "off", "w": {"x": 7.0}}), json!({"of": 2.0}), 1)]
#[case::a_vector(json!({"a": "of", "w": [7.0]}), json!({"of": 2.0}), 1)]
fn the_words_of_the_same_text_are_used_again(
    #[case] stored: Value,
    #[case] words: Value,
    #[case] asked: usize,
) {
    let options = json!({"skip_existing": true});
    let stored = Stored(stored);
    let after = encoded(&options, &json!({"a": "of"}), Some(&stored));
    assert_eq!(after, (words, asked));
}

#[rstest]
#[case::unknown_type(json!({"prune_type": "x", "prune_ratio": 1}), "java.lang.IllegalArgumentException: Unknown prune type: x")]
#[case::ratio_alone(json!({"prune_ratio": 1}), "java.lang.IllegalArgumentException: prune_ratio field is not supported when prune_type is not provided")]
#[case::no_ratio(json!({"prune_type": "top_k"}), "[prune_ratio] required property is missing")]
#[case::text_for_a_number(json!({"prune_type": "top_k", "prune_ratio": "x"}), "[prune_ratio] property cannot be converted to a double [x]")]
#[case::wrong_ratio(json!({"prune_type": "max_ratio", "prune_ratio": 1}), "java.lang.IllegalArgumentException: Illegal prune_ratio 1.000000 for prune_type: max_ratio. prune_ratio should be in the range [0, 1).")]
fn wrong_options_are_refused(#[case] mut options: Value, #[case] expected: &str) {
    options["model_id"] = json!("m");
    options["field_map"] = json!({"a": "w"});
    assert_eq!(refusal(&json!({"sparse_encoding": options})), expected);
}
