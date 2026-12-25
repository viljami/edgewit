//! What an index finds under a name. The errors for wrong definitions are in the compat tests (`analysis_errors.rs`).

use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};

use super::Analyzers;
use crate::{
    analysis::{definitions::Definitions, differences::Differences},
    error::IndexError,
};

fn definitions(settings: &[(&str, Value)]) -> Definitions {
    let mut definitions = Definitions::default();
    for (key, value) in settings {
        definitions.set(key, value);
    }
    definitions
}

fn build(settings: &[(&str, Value)]) -> Result<Arc<Analyzers>, IndexError> {
    Analyzers::build(&definitions(settings), Differences::default())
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

/// OpenSearch builds the normalizers before it says which analyzers failed.
#[test]
fn a_wrong_normalizer_is_named_before_a_wrong_analyzer() {
    let error = build(&[
        ("analyzer.a.tokenizer", json!("zz")),
        ("normalizer.n.filter", json!("stop")),
    ])
    .unwrap_err();

    assert_eq!(
        error.reason,
        "Custom normalizer [n] may not use filter [stop]"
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

/// An index keeps its analyzers when `index.max_ngram_diff` or `index.max_shingle_diff` is lowered after it was made.
#[rstest]
#[case::tokenizer(&[
    ("tokenizer.t.type", json!("ngram")),
    ("tokenizer.t.max_gram", json!(5)),
    ("analyzer.a.tokenizer", json!("t")),
])]
#[case::filter(&[
    ("filter.f.type", json!("ngram")),
    ("filter.f.max_gram", json!(5)),
    ("analyzer.a.tokenizer", json!("keyword")),
    ("analyzer.a.filter", json!("f")),
])]
#[case::shingles(&[
    ("filter.f.type", json!("shingle")),
    ("filter.f.max_shingle_size", json!(5)),
    ("analyzer.a.tokenizer", json!("keyword")),
    ("analyzer.a.filter", json!("f")),
])]
#[case::synonyms(&[
    ("filter.f.type", json!("synonym")),
    ("filter.f.synonyms", json!([(0..1001).map(|at| format!("w{at}")).collect::<Vec<_>>().join(",")])),
    ("analyzer.a.tokenizer", json!("standard")),
    ("analyzer.a.filter", json!("f")),
])]
fn an_index_that_exists_keeps_its_long_pieces(#[case] settings: &[(&str, Value)]) {
    let definitions = definitions(settings);
    let limits = Differences {
        ngrams: Some(1),
        shingles: Some(1),
        synonyms: None,
        stored: false,
    };

    assert!(Analyzers::build(&definitions, limits).is_err());
    let analyzers = Analyzers::rebuild(&definitions, limits, Differences::ANY).unwrap();
    assert_eq!(analyzers.differences(), limits);
}

/// A synonym filter can name the analyzer that reads its rules, whatever the order of their names.
#[test]
fn synonyms_are_read_by_the_analyzer_they_name() {
    let analyzers = build(&[
        ("analyzer.z.tokenizer", json!("whitespace")),
        ("analyzer.z.filter", json!("uppercase")),
        ("filter.f.type", json!("synonym")),
        ("filter.f.synonyms", json!(["a => b"])),
        ("filter.f.synonym_analyzer", json!("z")),
        ("analyzer.a.tokenizer", json!("whitespace")),
        ("analyzer.a.filter", json!("f")),
    ])
    .unwrap();

    assert_eq!(words(&analyzers, "a", "a A"), ["a", "B"]);
}

#[test]
fn analyzers_cannot_wait_for_each_other() {
    let error = build(&[
        ("filter.f.type", json!("synonym")),
        ("filter.f.synonyms", json!(["a => b"])),
        ("filter.f.synonym_analyzer", json!("b")),
        ("filter.g.type", json!("synonym_graph")),
        ("filter.g.synonyms", json!(["a => b"])),
        ("filter.g.synonym_analyzer", json!("a")),
        ("analyzer.a.tokenizer", json!("whitespace")),
        ("analyzer.a.filter", json!("f")),
        ("analyzer.b.tokenizer", json!("whitespace")),
        ("analyzer.b.filter", json!("g")),
    ])
    .unwrap_err();

    assert_eq!(
        error.reason,
        "Circular analyzer dependency detected via synonym_analyzer: [a, b]"
    );
}
