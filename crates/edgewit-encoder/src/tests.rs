//! Whole models against what `PyTorch` says to the same texts. `tests/files/models.py` made them.

use std::{
    collections::HashMap,
    fs::File,
    path::{Path, PathBuf},
};

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;

/// More than any of the models needs.
const PLENTY: usize = 1 << 20;

pub fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

/// The unpacked model of the archive `name`.
pub fn unpacked(name: &str) -> TempDir {
    let dir = TempDir::new().unwrap();
    package::unpack(File::open(file(name)).unwrap(), dir.path(), 1 << 20, true).unwrap();
    dir
}

fn load(name: &str, config: &Value, most: usize) -> Result<Encoder, Error> {
    let config = Config::read(config).unwrap();
    Encoder::load(unpacked(name).path(), &config, most)
}

type Answers = HashMap<String, Vec<HashMap<String, Value>>>;

#[fixture]
fn answers() -> Answers {
    serde_json::from_reader(File::open(file("answers.json")).unwrap()).unwrap()
}

/// How far apart the numbers of two vectors are at most.
pub fn apart(one: &[f32], other: &[f32]) -> f32 {
    assert_eq!(one.len(), other.len());
    one.iter()
        .zip(other)
        .fold(0.0, |most, (x, y)| most.max((x - y).abs()))
}

#[rstest]
fn a_model_says_what_pytorch_says(
    answers: Answers,
    #[values("bert", "roberta", "distilbert", "mpnet", "albert")] kind: &str,
    #[values(
        ("onnx", "MEAN", "mean"),
        ("onnx", "cls", "first"),
        // The script has its own way to make one vector, whatever the registration says.
        ("torch", "MAX", "sentence")
    )]
    way: (&str, &str, &str),
) {
    let (format, pooling, answer) = way;
    let config = json!({"pooling_mode": pooling});
    let encoder = load(&format!("{kind}-{format}.zip"), &config, PLENTY).unwrap();
    for expected in &answers[kind] {
        let text = expected["text"].as_str().unwrap();
        let vector: Vec<f32> = serde_json::from_value(expected[answer].clone()).unwrap();
        let far = apart(&encoder.encode(text).unwrap(), &vector);
        assert!(far < 5e-6, "[{text}] is {far} away");
    }
}

#[test]
fn a_vector_is_as_long_as_one_when_the_registration_asks_for_it() {
    let config = json!({"normalize_result": true});
    let encoder = load("bert-onnx.zip", &config, PLENTY).unwrap();
    let vector = encoder.encode("water").unwrap();
    let length: f32 = vector.iter().map(|x| x * x).sum();
    assert!((length - 1.0).abs() < 1e-5, "{length}");
}

#[rstest]
fn a_model_takes_only_the_memory_that_it_may(
    #[values("bert-onnx.zip", "bert-torch.zip")] name: &str,
) {
    let bytes = load(name, &json!({}), PLENTY).unwrap().bytes;
    assert!(bytes > 4_000, "{bytes}");
    assert_eq!(load(name, &json!({}), bytes).unwrap().bytes, bytes);
    let refused = load(name, &json!({}), bytes - 1).unwrap_err();
    assert!(matches!(refused, Error::Memory { most } if most == bytes - 1));
    let reason = format!("The model needs more than the {} bytes", bytes - 1);
    assert!(refused.to_string().starts_with(&reason), "{refused}");
}

#[test]
fn the_tokenizer_of_another_model_is_refused() {
    let dir = unpacked("bert-onnx.zip");
    let tokenizer = dir.path().join(package::TOKENIZER);
    let written = std::fs::read_to_string(&tokenizer).unwrap();
    let vocabulary = |from: &str, to: &str| written.replace(from, to);
    std::fs::write(&tokenizer, vocabulary("\"water\":23", "\"water\":31")).unwrap();
    let encoder = Encoder::load(dir.path(), &Config::default(), PLENTY).unwrap();
    assert!(encoder.encode("hot").is_ok());
    let refused = encoder.encode("water").unwrap_err();
    assert_eq!(
        refused.to_string(),
        "The tokenizer cannot be used: it has pieces that the model does not know"
    );
}

#[test]
fn a_text_is_cut_to_what_the_model_takes() {
    let dir = unpacked("bert-onnx.zip");
    let tokenizer = dir.path().join(package::TOKENIZER);
    let written = std::fs::read_to_string(&tokenizer).unwrap();
    std::fs::write(
        &tokenizer,
        written.replace("\"max_length\":16", "\"max_length\":99"),
    )
    .unwrap();
    let encoder = Encoder::load(dir.path(), &Config::default(), PLENTY).unwrap();
    // It has places for 20 pieces, of which one is the mark before the text.
    let long = encoder.encode(&"hot ".repeat(50)).unwrap();
    assert_eq!(long, encoder.encode(&"hot ".repeat(19)).unwrap());
    assert_ne!(long, encoder.encode(&"hot ".repeat(17)).unwrap());
}

#[test]
fn a_missing_file_is_an_error() {
    let dir = TempDir::new().unwrap();
    let refused = Encoder::load(dir.path(), &Config::default(), PLENTY).unwrap_err();
    assert!(
        refused
            .to_string()
            .starts_with("The model cannot be read: "),
        "{refused}"
    );
}
