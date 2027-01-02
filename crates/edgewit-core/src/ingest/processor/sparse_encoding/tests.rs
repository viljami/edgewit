//! What a text gets from a sparse model. A word is found with the number of its letters. The errors are those of
//! OpenSearch 3.10.1. What is the same as for vectors is in the tests of `text_embedding`.

use edgewit_neural_stats::usage::SEISMIC_ENCODING;
use rstest::rstest;
use serde_json::{Map, Value, json};

use super::super::tests::{document, refusal};
use crate::ingest::{
    Pipeline, Stores,
    models::{Models, Wish},
    processor::{Env, Target},
};

/// `source` after `sparse_encoding` with `options`, and how many texts the model got.
fn encoded(options: &Value, source: &Value, target: Option<&dyn Target>) -> (Value, usize) {
    let mut options = options.clone();
    options["model_id"] = json!("m");
    options["field_map"] = json!({"a": "w"});
    let pipeline = json!({"processors": [{"sparse_encoding": options}]});
    let pipeline = Pipeline::parse("p", &pipeline, &Stores::default()).unwrap();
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

    fn by_number(&self, _: &str) -> Vec<String> {
        Vec::new()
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

/// The index `logs`, whose fields at these paths take numbers.
struct Numbered(&'static [&'static str]);

impl Target for Numbered {
    fn stored(&self, _: &str, _: &str, _: Option<&str>) -> Option<Map<String, Value>> {
        None
    }

    fn by_number(&self, index: &str) -> Vec<String> {
        assert_eq!(index, "logs");
        self.0.iter().map(|path| (*path).to_owned()).collect()
    }

    fn max_tokens(&self, _: &str) -> usize {
        0
    }
}

#[rstest]
#[case::none(&["other"], json!(["word", "word", "word"]), 0)]
#[case::one(&["v"], json!(["number", "word", "word"]), 1)]
#[case::in_an_object(&["o.w"], json!(["word", "number", "word"]), 1)]
#[case::of_a_list(&["l.sparse_encoding"], json!(["word", "word", "number"]), 1)]
#[case::all(&["v", "o.w", "l"], json!(["number", "number", "number"]), 1)]
fn a_field_for_numbers_gets_numbers(
    #[case] paths: &'static [&'static str],
    #[case] expected: Value,
    #[case] counted: usize,
) {
    let options = json!({"model_id": "m", "field_map": {"a": "v", "o": {"b": "w"}, "c": "l"}});
    let pipeline = json!({"processors": [{"sparse_encoding": options}]});
    let pipeline = Pipeline::parse("p", &pipeline, &Stores::default()).unwrap();
    let source = json!({"a": "x", "o": {"b": "x"}, "c": ["x"]});
    let lookup = |_: &str| None;
    let target = Numbered(paths);
    let mut models = Models::default();
    for is_first in [true, false] {
        let mut doc = document(&source);
        let mut used = Vec::new();
        let mut env = Env {
            models: Some(&mut models),
            target: Some(&target),
            used: Some(&mut used),
            ..Env::new(&lookup)
        };
        pipeline.run("p", &mut doc, &mut env).unwrap();
        assert_eq!(models.take_wait(), is_first);
        for request in models.requests() {
            let word = match request.wish {
                Wish::Tokens => "number",
                _ => "word",
            };
            models.answer(request, Ok(vec![json!({word: 1})]));
        }
        if !is_first {
            let ctx = doc.ctx();
            let places = [&ctx["v"], &ctx["o"]["w"], &ctx["l"][0]["sparse_encoding"]];
            let found = places.map(|words| words.as_object().unwrap().keys().next().unwrap());
            assert_eq!(json!(found), expected);
            let numbered = used.iter().filter(|usage| **usage == SEISMIC_ENCODING);
            assert_eq!(numbered.count(), counted);
        }
    }
}
