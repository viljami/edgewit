//! What a normalizer makes of a text. The errors for wrong definitions are in the compat tests (`normalizers.rs`).

use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};

use super::{Analyzers, Normalizer};
use crate::analysis::{Analyzer, definitions::Definitions, differences::Differences};

/// The analyzers of an index with the normalizer `n`.
fn with(settings: &[(&str, Value)]) -> Arc<Analyzers> {
    let mut definitions = Definitions::default();
    for (key, value) in settings {
        definitions.set(key, value);
    }
    Analyzers::build(&definitions, Differences::default()).unwrap()
}

fn terms(analyzer: &Analyzer, text: &str) -> Vec<String> {
    let tokens = analyzer.analyze(text);
    tokens.into_iter().map(|token| token.text).collect()
}

#[rstest]
#[case::nothing(&[("normalizer.n.type", json!("custom"))], "Ab É", "Ab É")]
#[case::filters_in_order(&[("normalizer.n.filter", json!(["lowercase", "asciifolding"]))], "Ab É", "ab e")]
#[case::char_filters_come_first(&[
    ("char_filter.and.type", json!("mapping")),
    ("char_filter.and.mappings", json!(["&=>AND"])),
    ("normalizer.n.char_filter", json!("and")),
    ("normalizer.n.filter", json!("lowercase")),
], "A&B", "aandb")]
#[case::filter_of_the_index(&[
    ("filter.start.type", json!("truncate")),
    ("filter.start.length", json!(2)),
    ("normalizer.n.filter", json!("start")),
], "abc d", "ab")]
#[case::built_in(&[("normalizer.n.type", json!("lowercase"))], "Ab É", "ab é")]
fn a_text_is_changed_whole(
    #[case] settings: &[(&str, Value)],
    #[case] text: &str,
    #[case] expected: &str,
) {
    let analyzers = with(settings);
    let normalizer = analyzers.normalizer("n").unwrap();

    assert_eq!(normalizer.normalize(text), expected);
    assert_eq!(terms(normalizer.whole(), text), [expected]);
}

#[test]
fn only_a_defined_one_splits_words() {
    let analyzers = with(&[("normalizer.n.filter", json!("uppercase"))]);
    let normalizer = analyzers.normalizer("n").unwrap();

    assert_eq!(terms(normalizer.words(), " a  b"), ["A", "B"]);
    assert_eq!(terms(Normalizer::lowercase().words(), "A  b"), ["a  b"]);
}

/// Lucene's `WhitespaceTokenizer` cuts a word after 255 characters.
#[test]
fn a_long_word_is_cut() {
    let analyzers = with(&[("normalizer.n.type", json!("custom"))]);
    let normalizer = analyzers.normalizer("n").unwrap();

    let lengths: Vec<usize> = terms(normalizer.words(), &"a".repeat(300))
        .iter()
        .map(String::len)
        .collect();

    assert_eq!(lengths, [255, 45]);
}

#[test]
fn an_index_can_define_lowercase_again() {
    let analyzers = with(&[("normalizer.lowercase.filter", json!("uppercase"))]);
    let named = |name| {
        let found = analyzers.normalizer(name);
        found.map(|normalizer| normalizer.normalize("Ab"))
    };

    assert_eq!(named("lowercase"), Some("AB".to_owned()));
    assert_eq!(named("n"), None);
    let builtin = Analyzers::builtin();
    assert_eq!(
        builtin.normalizer("lowercase").unwrap().normalize("Ab"),
        "ab"
    );
}
