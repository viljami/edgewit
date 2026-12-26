//! Whole models against what `PyTorch` says to the same pairs of texts. `tests/files/rankers.py` made them.

use std::{collections::HashMap, fs::File};

use rstest::rstest;
use serde::Deserialize;

use super::*;
use crate::tests::{apart, file, unpacked};

/// More than any of the models needs.
const PLENTY: usize = 1 << 20;

#[derive(Deserialize)]
struct Answer {
    pair: (String, String),
    scores: Vec<f32>,
}

fn load(name: &str, most: usize) -> Result<Ranker, Error> {
    Ranker::load(unpacked(name).path(), &Config::default(), most)
}

#[rstest]
fn a_model_says_what_pytorch_says(
    #[values("bert", "roberta", "distilbert", "mpnet", "albert", "electra")] kind: &str,
    #[values("onnx", "torch")] format: &str,
) {
    let mut answers: HashMap<String, Vec<Answer>> =
        serde_json::from_reader(File::open(file("rankers.json")).unwrap()).unwrap();
    let ranker = load(&format!("ranker-{kind}-{format}.zip"), PLENTY).unwrap();
    for Answer { pair, scores } in answers.remove(kind).unwrap() {
        let said = ranker.score(&pair.0, &pair.1).unwrap();
        assert!(
            apart(&said, &scores) < 1e-5,
            "{pair:?}: {said:?}, not {scores:?}"
        );
    }
}

#[test]
fn a_model_takes_the_memory_of_its_numbers() {
    let bytes = load("ranker-bert-onnx.zip", PLENTY).unwrap().bytes;
    assert!(load("ranker-bert-onnx.zip", bytes).is_ok());
    let refused = load("ranker-bert-onnx.zip", bytes - 1).unwrap_err();
    assert!(matches!(refused, Error::Memory { .. }));
}

#[test]
fn a_model_that_makes_vectors_compares_nothing() {
    let refused = load("bert-onnx.zip", PLENTY).unwrap_err().to_string();
    assert_eq!(
        refused,
        "The model cannot be used: it has no [classifier]: it is no model that compares two texts"
    );
}

#[rstest]
#[case::single_texts(
    "\"pair\"",
    "\"other\"",
    "The tokenizer cannot be used: it does not say how to join two texts"
)]
#[case::other_pieces(
    "\"cellar\":",
    "\"attic\":99,\"cellar\":",
    "The tokenizer cannot be used: it has pieces that the model does not know"
)]
fn a_tokenizer_of_another_model_is_refused(
    #[case] from: &str,
    #[case] to: &str,
    #[case] reason: &str,
) {
    let dir = unpacked("ranker-bert-onnx.zip");
    let path = dir.path().join(crate::package::TOKENIZER);
    let tokenizer = std::fs::read_to_string(&path).unwrap();
    assert!(tokenizer.contains(from));
    std::fs::write(&path, tokenizer.replace(from, to)).unwrap();
    let ranker = Ranker::load(dir.path(), &Config::default(), PLENTY);
    let refused = ranker.and_then(|ranker| ranker.score("the attic", "water"));
    assert_eq!(refused.unwrap_err().to_string(), reason);
}
