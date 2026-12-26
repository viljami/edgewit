//! Whole tokenizers against Hugging Face's `tokenizers`. `tests/files/tokenizers.py` made them.

use std::{collections::HashMap, fs::File};

use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::tests::file;

#[derive(Deserialize)]
struct Example {
    tokenizer: Value,
    texts: Vec<(String, Vec<u32>)>,
}

#[test]
fn a_text_gets_the_pieces_that_the_model_learned_with() {
    let examples = File::open(file("tokenizers.json")).unwrap();
    let examples: HashMap<String, Example> = serde_json::from_reader(examples).unwrap();
    assert_eq!(examples.len(), 7);
    for (name, example) in examples {
        let tokenizer = Tokenizer::read(example.tokenizer.to_string().as_bytes()).unwrap();
        for (text, ids) in example.texts {
            assert_eq!(tokenizer.encode(&text), ids, "{name}: {text:?}");
        }
    }
}

fn word_piece() -> Value {
    json!({"model": {"vocab": {"[UNK]": 0, "a": 1, "b": 2, "##b": 3, "ab": 4}, "unk_token": "[UNK]"}})
}

#[test]
fn an_older_file_needs_no_kind_and_no_limit() {
    let mut json = word_piece();
    json["pre_tokenizer"] = json!({"type": "WhitespaceSplit"});
    let tokenizer = Tokenizer::read(json.to_string().as_bytes()).unwrap();
    assert_eq!(tokenizer.most, 512);
    assert_eq!(tokenizer.encode("ab abb c"), [4, 4, 3, 0]);
    assert_eq!(tokenizer.encode(&"a ".repeat(600)).len(), 512);
}

#[test]
fn the_longest_added_piece_at_the_first_place_wins() {
    let mut json = word_piece();
    json["added_tokens"] = json!([
        {"id": 7, "content": "<a"}, {"id": 8, "content": "<a>"}, {"id": 9, "content": "b>"}, {"id": 6, "content": ""}
    ]);
    let tokenizer = Tokenizer::read(json.to_string().as_bytes()).unwrap();
    assert_eq!(tokenizer.encode("a<a>b<a"), [1, 8, 2, 7]);
}

#[test]
fn a_limit_below_the_marks_leaves_the_marks() {
    let mut json = word_piece();
    json["post_processor"] = json!({"type": "BertProcessing", "cls": ["c", 5], "sep": ["s", 6]});
    json["truncation"] = json!({"max_length": 1});
    let tokenizer = Tokenizer::read(json.to_string().as_bytes()).unwrap();
    assert_eq!(tokenizer.encode("a"), [5, 6]);
}

#[rstest]
#[case::no_json("{", "The tokenizer cannot be used: EOF while parsing")]
#[case::bpe(
    r#"{"model": {"type": "BPE"}}"#,
    "The tokenizer cannot be used: it cuts words by [BPE]; Edgewit knows [WordPiece] and [Unigram]"
)]
#[case::unknown_step(
    r#"{"model": {"vocab": {}, "unk_token": ""}, "pre_tokenizer": {"type": "Digits"}}"#,
    "The tokenizer cannot be used: unknown variant `Digits`"
)]
#[case::bytes(
    r#"{"model": {"type": "Unigram", "vocab": [["a", -1.0]], "unk_id": 0, "byte_fallback": true}}"#,
    "The tokenizer cannot be used: it has no piece for what is unknown, or writes it as bytes"
)]
fn other_tokenizers_are_refused(#[case] json: &str, #[case] reason: &str) {
    let refused = Tokenizer::read(json.as_bytes()).unwrap_err().to_string();
    assert!(refused.starts_with(reason), "{refused}");
}
