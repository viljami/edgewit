//! Texts that would grow past what Edgewit holds are refused, and those that cannot are not looked at twice.

use rstest::rstest;
use serde_json::{Value, json};

use crate::analysis::{
    Analyzer, TooLong, definitions::Definitions, differences::Differences, registry::Analyzers,
};

/// An analyzer of `parts`, with a `keyword` tokenizer unless they have another.
fn analyzer(parts: &Value) -> Analyzer {
    let mut definitions = Definitions::default();
    definitions.set("analyzer.a.tokenizer", &json!("keyword"));
    for (group, component) in parts.as_object().unwrap() {
        let used = if group == "tokenizer" {
            json!("it")
        } else {
            json!(["it"])
        };
        definitions.set(&format!("analyzer.a.{group}"), &used);
        for (key, value) in component.as_object().unwrap() {
            definitions.set(&format!("{group}.it.{key}"), value);
        }
    }
    let analyzers = Analyzers::build(&definitions, Differences::ANY).unwrap();
    analyzers.analyzer("a").unwrap()
}

/// Why an analyzer of `parts` cannot index `text`.
fn too_long(parts: &Value, text: &str) -> Option<TooLong> {
    analyzer(parts).too_long(text)
}

/// Whether a text of `bytes` has to be analyzed to know that it fits.
#[rstest]
#[case::short_words(json!({"tokenizer": {"type": "standard"}}), 5_000_000, false)]
#[case::longest_word_that_fits(json!({}), 32_766 / 4, false)]
#[case::longer_word(json!({}), 32_766 / 4 + 1, true)]
#[case::few_starts(json!({"tokenizer": {"type": "edge_ngram", "max_gram": 20}}), 20_000, false)]
#[case::many_starts(json!({"tokenizer": {"type": "ngram", "min_gram": 1, "max_gram": 20}}), 1_000_000, true)]
#[case::starts_of_every_path(
    json!({"tokenizer": {"type": "path_hierarchy"}, "filter": {"type": "edge_ngram"}}), 100_000, true
)]
#[case::starts_of_every_rest(
    json!({"tokenizer": {"type": "pattern", "pattern": "(?=(.*)).", "group": 1}, "filter": {"type": "edge_ngram"}}),
    100_000,
    true
)]
#[case::starts_of_words(
    json!({"tokenizer": {"type": "pattern", "pattern": " "}, "filter": {"type": "edge_ngram"}}), 100_000, false
)]
fn texts_that_may_not_fit(#[case] parts: Value, #[case] bytes: usize, #[case] expected: bool) {
    assert_eq!(analyzer(&parts).0.chain.may_be_too_long(bytes), expected);
}

/// Each would take gigabytes.
#[rstest]
#[case::every_start_of_a_text(json!({"tokenizer": {"type": "edge_ngram", "max_gram": 1_000_000}}), 40_000)]
#[case::the_rest_of_the_text_as_a_token_for_each_letter(
    json!({"tokenizer": {"type": "pattern", "pattern": "(?=(.*)).", "group": 1}}),
    100_000
)]
#[case::a_filter_on_each_letter(
    json!({"filter": {"type": "pattern_replace", "pattern": ".", "replacement": "x".repeat(50_000)}}),
    100_000
)]
#[case::a_char_filter_on_each_letter(
    json!({"char_filter": {"type": "pattern_replace", "pattern": ".", "replacement": "x".repeat(50_000)}}),
    100_000
)]
#[case::a_mapping_of_each_letter(
    json!({"char_filter": {"type": "mapping", "mappings": [format!("a=>{}", "x".repeat(50_000))]}}),
    100_000
)]
#[case::the_rest_of_the_text_for_each_letter(
    json!({"filter": {"type": "pattern_replace", "pattern": "(?=(.*)).", "replacement": "$1".repeat(20)}}),
    100_000
)]
#[case::every_part_of_a_compound(
    json!({"filter": {
        "type": "dictionary_decompounder",
        "word_list": (1..=1_000).map(|letters| "a".repeat(letters)).collect::<Vec<_>>(),
        "max_subword_size": 1_000,
    }}),
    100_000
)]
fn growth_ends(#[case] parts: Value, #[case] letters: usize) {
    assert_eq!(
        too_long(&parts, &"a".repeat(letters)),
        Some(TooLong::Tokens)
    );
}

#[rstest]
#[case::keyword(json!({}), 32_766, None)]
#[case::keyword_too_long(json!({}), 32_767, Some(32_767))]
#[case::a_short_text_that_grows(
    json!({"filter": {"type": "pattern_replace", "pattern": "a", "replacement": "x".repeat(20_000)}}),
    2,
    Some(40_000)
)]
#[case::words_of_a_length(json!({"tokenizer": {"type": "standard"}}), 100_000, None)]
#[case::ngrams(json!({"tokenizer": {"type": "ngram"}}), 100_000, None)]
fn terms_have_a_longest_length(
    #[case] parts: Value,
    #[case] letters: usize,
    #[case] bytes: Option<usize>,
) {
    let term = match too_long(&parts, &"a".repeat(letters)) {
        Some(TooLong::Term(term)) => Some(term.len()),
        Some(TooLong::Tokens) => panic!("too many tokens"),
        None => None,
    };

    assert_eq!(term, bytes);
}
