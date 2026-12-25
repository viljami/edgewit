//! Text values to positioned tokens and lengths, and the tokenizer that reads them back.

use serde_json::{Value, json};
use tantivy::{
    schema::OwnedValue,
    tokenizer::{TokenStream, Tokenizer},
};

use super::{Positioned, json_objects};
use crate::{
    analysis::{Analyzer, definitions::Definitions, differences::Differences, registry::Analyzers},
    fields::Indexed,
};

fn encode(values: &[&str], analyzer: &Analyzer) -> (String, u32, u32) {
    super::encode(values, analyzer, None)
}

fn named(name: &str) -> Analyzer {
    Analyzer::named(name).unwrap()
}

/// Splits at spaces, and then has the filter `settings`.
fn with_filter(settings: &Value) -> Analyzer {
    let mut definitions = Definitions::default();
    for (key, value) in settings.as_object().unwrap() {
        definitions.set(&format!("filter.f.{key}"), value);
    }
    definitions.set("analyzer.a.tokenizer", &json!("whitespace"));
    definitions.set("analyzer.a.filter", &json!("f"));
    let analyzers = Analyzers::build(&definitions, Differences::ANY).unwrap();
    analyzers.analyzer("a").unwrap()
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
    let (encoded, length, shared) = encode(&["The quick fox"], &named("standard"));

    assert_eq!(
        read_back(&encoded),
        [("the".into(), 0), ("quick".into(), 1), ("fox".into(), 2)]
    );
    assert_eq!((length, shared), (3, 0));
}

#[test]
fn later_values_start_a_position_gap_after_the_last_token() {
    let (encoded, length, shared) = encode(&["a b", "c"], &named("standard"));

    assert_eq!(
        read_back(&encoded),
        [("a".into(), 0), ("b".into(), 1), ("c".into(), 102)]
    );
    assert_eq!((length, shared), (3, 0));
}

#[test]
fn stop_words_leave_gaps_and_do_not_count() {
    let (encoded, length, shared) = encode(&["the fox and dog"], &named("stop"));

    assert_eq!(read_back(&encoded), [("fox".into(), 1), ("dog".into(), 3)]);
    assert_eq!((length, shared), (2, 0));
}

/// As Lucene's `discountOverlaps`: the length of a document counts the places that have words.
#[test]
fn words_at_the_same_place_are_counted_apart() {
    let analyzer = with_filter(&json!({"type": "synonym", "synonyms": ["fox, dog, cat"]}));
    let (encoded, length, shared) = encode(&["a fox", "dog"], &analyzer);

    let read: Vec<(String, usize)> = read_back(&encoded);
    let places: Vec<usize> = read.iter().map(|(_, place)| *place).collect();
    assert_eq!(places, [0, 1, 1, 1, 102, 102, 102]);
    assert_eq!((length, shared), (3, 4));

    let values = [("t".to_owned(), Indexed::Text("fox".into(), analyzer))];
    let (_, norms) = json_objects(&values).unwrap();
    let shared = ("t\u{1E}".to_owned(), OwnedValue::I64(2));
    assert_eq!(
        norms,
        OwnedValue::Object(vec![("t".into(), OwnedValue::I64(1)), shared])
    );
}

#[test]
fn separator_chars_are_dropped_from_tokens() {
    let (encoded, _, _) = encode(&["a\u{1F}b\u{1E}c"], &named("keyword"));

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

/// A word that counts three times is there three times, where it stands.
#[test]
fn words_that_count_more_than_once() {
    let counted = with_filter(&json!({"type": "delimited_term_freq"}));
    let (encoded, length, shared) = encode(&["a|3 b", "a|2"], &counted);

    let (a, b): (String, String) = ("a".into(), "b".into());
    assert_eq!(
        read_back(&encoded),
        [
            (a.clone(), 0),
            (a.clone(), 0),
            (a.clone(), 0),
            (b, 1),
            (a.clone(), 102),
            (a, 102)
        ]
    );
    assert_eq!((length, shared), (6, 0));

    // An index that keeps each word once counts it once.
    let (encoded, length, _) = encode(&["a|3 b"], &counted.once());
    assert_eq!((read_back(&encoded).len(), length), (2, 2));
}

/// Of the words at one place, the first makes the text longer, and the others are left out of its length once.
#[test]
fn words_at_one_place_that_count_more_than_once() {
    let mut definitions = Definitions::default();
    definitions.set("filter.g.type", &json!("edge_ngram"));
    definitions.set("filter.g.max_gram", &json!(2));
    definitions.set("analyzer.a.tokenizer", &json!("whitespace"));
    definitions.set("analyzer.a.filter", &json!(["delimited_term_freq", "g"]));
    let analyzers = Analyzers::build(&definitions, Differences::ANY).unwrap();
    let (encoded, length, shared) = encode(&["ab|3"], &analyzers.analyzer("a").unwrap());

    assert_eq!(read_back(&encoded).len(), 6);
    assert_eq!((length, shared), (5, 1));
}
