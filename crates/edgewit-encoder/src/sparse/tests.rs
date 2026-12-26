//! Whole models against what `PyTorch` says to the same texts. `tests/files/sparse.py` made them.

use std::{collections::BTreeMap, fs::File};

use rstest::rstest;
use serde::Deserialize;

use super::*;
use crate::tests::{file, unpacked};

/// More than any of the models needs.
const PLENTY: usize = 1 << 20;

#[derive(Deserialize)]
struct Answer {
    text: String,
    words: BTreeMap<String, f32>,
}

fn load(name: &str, most: usize) -> Result<Sparse, Error> {
    Sparse::load(unpacked(name).path(), &Config::default(), most)
}

fn answers(kind: &str) -> Vec<Answer> {
    let mut answers: HashMap<String, Vec<Answer>> =
        serde_json::from_reader(File::open(file("sparse.json")).unwrap()).unwrap();
    answers.remove(kind).unwrap()
}

#[rstest]
fn a_model_finds_the_words_that_pytorch_finds(
    #[values("bert", "distilbert", "roberta")] kind: &str,
    #[values("onnx", "torch")] format: &str,
) {
    let model = load(&format!("sparse-{kind}-{format}.zip"), PLENTY).unwrap();
    for Answer { text, words } in answers(kind) {
        let found: BTreeMap<_, _> = model.words(&text, false).unwrap().into_iter().collect();
        assert!(found.keys().eq(words.keys()), "{text:?}: {found:?}");
        for (word, weight) in words {
            assert!((found[&word] - weight).abs() < 1e-5, "{text:?}: {word}");
        }
    }
}

#[test]
fn words_are_called_by_their_numbers_when_asked() {
    let model = load("sparse-bert-torch.zip", PLENTY).unwrap();
    let ids: HashMap<String, String> = (model.names.iter())
        .map(|(id, name)| (name.clone(), id.to_string()))
        .collect();
    let mut words = model.words("water", false).unwrap();
    for (word, _) in &mut words {
        word.clone_from(&ids[word]);
    }
    assert_eq!(model.words("water", true).unwrap(), words);
}

#[test]
fn the_vocabulary_is_kept_once() {
    let bytes = load("sparse-bert-torch.zip", PLENTY).unwrap().bytes;
    // 31 pieces, 20 places and 2 kinds of texts with 8 numbers each, a layer, the head, and what is added for each piece,
    // which the file has twice.
    let (table, layer, head) = ((31 + 20 + 2) * 8, 4 * 72 + 108 + 104 + 32, 72 + 16);
    assert_eq!(bytes, (table + 16 + layer + head + 2 * 31) * 4);
    assert!(load("sparse-bert-torch.zip", bytes).is_ok());
    let refused = load("sparse-bert-torch.zip", bytes - 1).unwrap_err();
    assert!(matches!(refused, Error::Memory { .. }));
}

#[rstest]
#[case::for_vectors("bert-onnx.zip")]
#[case::that_compares("ranker-bert-torch.zip")]
fn another_model_finds_no_words(#[case] name: &str) {
    assert_eq!(
        load(name, PLENTY).unwrap_err().to_string(),
        "The model cannot be used: it does not end as OpenSearch's sparse models do: it is no model that finds words"
    );
}
