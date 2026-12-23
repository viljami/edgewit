//! Text values to positioned tokens and lengths, and the tokenizer that reads them back.

use tantivy::{
    schema::OwnedValue,
    tokenizer::{TokenStream, Tokenizer},
};

use super::{Positioned, encode, json_objects};
use crate::{analysis::Analyzer, fields::Indexed};

fn named(name: &str) -> Analyzer {
    Analyzer::named(name).unwrap()
}

/// The tokens and positions the tokenizer reads from `encoded`.
fn read_back(encoded: &str) -> Vec<(String, usize)> {
    let mut tokenizer = Positioned;
    let mut stream = tokenizer.token_stream(encoded);
    let mut tokens = Vec::new();
    while stream.advance() {
        let token = stream.token();
        tokens.push((token.text.clone(), token.position));
    }
    tokens
}

#[test]
fn one_value_keeps_its_positions_and_counts_its_tokens() {
    let (encoded, length) = encode(&["The quick fox"], &named("standard"));

    assert_eq!(
        read_back(&encoded),
        [("the".into(), 0), ("quick".into(), 1), ("fox".into(), 2)]
    );
    assert_eq!(length, 3);
}

#[test]
fn later_values_start_a_position_gap_after_the_last_token() {
    let (encoded, length) = encode(&["a b", "c"], &named("standard"));

    assert_eq!(
        read_back(&encoded),
        [("a".into(), 0), ("b".into(), 1), ("c".into(), 102)]
    );
    assert_eq!(length, 3);
}

#[test]
fn stop_words_leave_gaps_and_do_not_count() {
    let (encoded, length) = encode(&["the fox and dog"], &named("stop"));

    assert_eq!(read_back(&encoded), [("fox".into(), 1), ("dog".into(), 3)]);
    assert_eq!(length, 2);
}

#[test]
fn separator_chars_are_dropped_from_tokens() {
    let (encoded, _) = encode(&["a\u{1F}b\u{1E}c"], &named("keyword"));

    assert_eq!(read_back(&encoded), [("abc".into(), 0)]);
}

#[test]
fn only_text_values_make_objects() {
    let values = [
        ("k".to_owned(), Indexed::Keyword("x".into())),
        (
            "t".to_owned(),
            Indexed::Text("Hello world".into(), named("standard")),
        ),
        (
            "t".to_owned(),
            Indexed::Text("again".into(), named("standard")),
        ),
    ];

    let (text, norms) = json_objects(&values).expect("text values");

    let OwnedValue::Object(text) = text else {
        panic!("not an object: {text:?}");
    };
    assert_eq!(text.len(), 1);
    assert_eq!(text[0].0, "t");
    assert_eq!(
        norms,
        OwnedValue::Object(vec![("t".into(), OwnedValue::I64(3))])
    );
    assert!(json_objects(&values[..1]).is_none());
}

#[test]
fn values_without_tokens_have_length_zero() {
    let values = [
        (
            "empty".to_owned(),
            Indexed::Text(String::new(), named("standard")),
        ),
        (
            "stop".to_owned(),
            Indexed::Text("the a".into(), named("stop")),
        ),
    ];

    let (_, norms) = json_objects(&values).expect("text values");

    assert_eq!(
        norms,
        OwnedValue::Object(vec![
            ("empty".into(), OwnedValue::I64(0)),
            ("stop".into(), OwnedValue::I64(0)),
        ])
    );
}
