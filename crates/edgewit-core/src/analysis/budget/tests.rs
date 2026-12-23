//! Texts that would grow past what Edgewit holds are refused, and those that cannot are not looked at twice.

use rstest::rstest;
use serde_json::{Value, json};

use crate::analysis::{TooLong, definitions::Definitions, registry::Analyzers};

/// Why an analyzer of `parts`, with a `keyword` tokenizer unless they have another, cannot index `text`.
fn too_long(parts: &Value, text: &str) -> Option<TooLong> {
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
    let analyzers = Analyzers::build(&definitions, None).unwrap();
    analyzers.analyzer("a").unwrap().too_long(text)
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
