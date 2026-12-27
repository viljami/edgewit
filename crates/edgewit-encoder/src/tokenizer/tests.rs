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

#[rstest]
#[case::both_fit("a", "b ab", 9, &[9, 1, 8, 2, 4, 8])]
#[case::just_so("a", "b ab", 6, &[9, 1, 8, 2, 4, 8])]
#[case::the_second_is_longer("a", "b a b a", 6, &[9, 1, 8, 2, 1, 8])]
#[case::the_first_is_longer("a b a b", "a", 6, &[9, 1, 2, 8, 1, 8])]
#[case::both_are_long("a a a a", "b b b b", 7, &[9, 1, 1, 8, 2, 2, 8])]
#[case::an_odd_piece_goes_to_the_second("a a a", "b b b", 6, &[9, 1, 8, 2, 2, 8])]
#[case::an_odd_piece_goes_to_the_longer_first("a a a", "b b", 6, &[9, 1, 1, 8, 2, 8])]
#[case::no_room("a", "b", 3, &[9, 8, 8])]
#[case::the_own_limit("a", &"b ".repeat(30), 99, &[9, 1, 8, 2, 2, 2, 2, 2, 2, 8])]
fn of_two_texts_the_longer_one_is_cut(
    #[case] one: &str,
    #[case] other: &str,
    #[case] most: usize,
    #[case] expected: &[u32],
) {
    let mut json = word_piece();
    json["pre_tokenizer"] = json!({"type": "WhitespaceSplit"});
    json["truncation"] = json!({"max_length": 10});
    json["post_processor"] = json!({"type": "BertProcessing", "sep": ["s", 8], "cls": ["c", 9]});
    let tokenizer = Tokenizer::read(json.to_string().as_bytes()).unwrap();
    let (ids, kinds) = tokenizer.encode_pair(one, other, most).unwrap();
    assert_eq!(ids, expected);
    let first = ids.iter().position(|id| *id == 8).unwrap() + 1;
    let expected: Vec<usize> = (0..ids.len()).map(|at| usize::from(at >= first)).collect();
    assert_eq!(kinds, expected);
}

#[test]
fn a_tokenizer_for_single_texts_joins_none() {
    let tokenizer = Tokenizer::read(word_piece().to_string().as_bytes()).unwrap();
    assert!(!tokenizer.takes_pairs());
    assert_eq!(tokenizer.encode_pair("a", "b", 9), None);
}
