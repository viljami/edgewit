//! Token filters against what OpenSearch 3.10.1's `_analyze` returned for the same tokens.

use rstest::rstest;

use super::Filter;
use crate::analysis::tokenizer::Tokenizer;

fn after(filter: &Filter, text: &str) -> Vec<(String, u32)> {
    filter
        .apply(Tokenizer::Whitespace(255).tokenize(text))
        .into_iter()
        .map(|token| (token.text, token.position))
        .collect()
}

#[rstest]
#[case::lowercase(Filter::Lowercase, "Ab İ", &[("ab", 0), ("i", 1)])]
#[case::uppercase(Filter::Uppercase, "ab ß ŉ", &[("AB", 0), ("ß", 1), ("ŉ", 2)])]
#[case::stop_keeps_gaps(Filter::english_stop(), "the fox and dog", &[("fox", 1), ("dog", 3)])]
#[case::stop_is_case_sensitive(Filter::english_stop(), "The fox", &[("The", 0), ("fox", 1)])]
#[case::stop_ignore_case(
    Filter::Stop { words: vec!["the".into(), "A".into()], ignore_case: true },
    "The A an",
    &[("an", 2)]
)]
fn filters(#[case] filter: Filter, #[case] text: &str, #[case] expected: &[(&str, u32)]) {
    let expected: Vec<(String, u32)> = expected
        .iter()
        .map(|&(word, position)| (word.to_owned(), position))
        .collect();
    assert_eq!(after(&filter, text), expected);
}

#[test]
fn filters_by_name() {
    assert_eq!(Filter::named("stop"), Some(Filter::english_stop()));
    assert_eq!(
        Filter::named("lowercase").map(|f| f.name()),
        Some("lowercase")
    );
    assert_eq!(Filter::named("asciifolding"), None);
}
