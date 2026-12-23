//! What an index finds under a name. The errors for wrong definitions are in the compat tests (`analysis_errors.rs`).

use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};

use super::Analyzers;
use crate::{analysis::definitions::Definitions, error::IndexError};

fn definitions(settings: &[(&str, Value)]) -> Definitions {
    let mut definitions = Definitions::default();
    for (key, value) in settings {
        definitions.set(key, value);
    }
    definitions
}

fn build(settings: &[(&str, Value)]) -> Result<Arc<Analyzers>, IndexError> {
    Analyzers::build(&definitions(settings), None)
}

fn words(analyzers: &Analyzers, name: &str, text: &str) -> Vec<String> {
    let analyzer = analyzers.analyzer(name).unwrap();
    let tokens = analyzer.analyze(text);
    tokens.into_iter().map(|token| token.text).collect()
}

#[test]
fn an_index_can_define_a_built_in_name_again() {
    let analyzers = build(&[
        ("analyzer.english.tokenizer", json!("whitespace")),
        ("filter.lowercase.type", json!("uppercase")),
        ("analyzer.up.tokenizer", json!("whitespace")),
        ("analyzer.up.filter", json!("lowercase")),
    ])
    .unwrap();

    assert_eq!(words(&analyzers, "english", "The foxes"), ["The", "foxes"]);
    assert_eq!(words(&analyzers, "up", "a fox"), ["A", "FOX"]);
    assert_eq!(words(&analyzers, "finnish", "talossa"), ["talo"]);
    assert!(analyzers.analyzer("nope").is_none());
}

#[rstest]
#[case::none(&[], &["the"], false)]
#[case::defined(&[("analyzer.default.type", json!("whitespace"))], &["The"], false)]
#[case::for_queries(&[("analyzer.default_search.type", json!("whitespace"))], &["the"], true)]
fn default_analyzers(
    #[case] settings: &[(&str, Value)],
    #[case] expected: &[&str],
    #[case] search: bool,
) {
    let analyzers = build(settings).unwrap();
    let tokens = analyzers.default_analyzer().analyze("The");
    let words: Vec<&str> = tokens.iter().map(|token| token.text.as_str()).collect();

    assert_eq!(words, expected);
    assert_eq!(analyzers.default_search().is_some(), search);
}

#[test]
fn a_normalizer_is_refused() {
    let error = build(&[("normalizer.n.type", json!("custom"))]).unwrap_err();

    assert_eq!(
        error.reason,
        "the normalizer [n] is not supported by Edgewit: Edgewit has no normalizers"
    );
}

#[test]
fn a_gap_below_0_is_refused() {
    let error = build(&[
        ("analyzer.a.tokenizer", json!("standard")),
        ("analyzer.a.position_increment_gap", json!(-1)),
    ])
    .unwrap_err();

    assert_eq!(
        error.reason,
        "[position_increment_gap] of [a] must be 0 or more in Edgewit, got [-1]"
    );
}

/// An index keeps its analyzers when `index.max_ngram_diff` is lowered after it was made.
#[test]
fn an_index_that_exists_keeps_its_ngrams() {
    let ngrams = definitions(&[
        ("tokenizer.t.type", json!("ngram")),
        ("tokenizer.t.max_gram", json!(5)),
        ("analyzer.a.tokenizer", json!("t")),
    ]);

    assert!(Analyzers::build(&ngrams, Some(1)).is_err());
    let analyzers = Analyzers::rebuild(&ngrams, Some(1)).unwrap();
    assert_eq!(analyzers.max_ngram_difference(), 1);
}
