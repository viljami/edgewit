//! Tokenizers against what OpenSearch 3.10.1's `_analyze` returned for the same text.

use rstest::rstest;

use super::Tokenizer;
use crate::analysis::budget::Budget;

/// `(text, start, end, type)` of each token.
fn spans(tokenizer: &Tokenizer, text: &str) -> Vec<(String, usize, usize, &'static str)> {
    tokenizer
        .tokenize(text, &mut Budget::default())
        .into_iter()
        .map(|token| (token.text, token.start, token.end, token.kind))
        .collect()
}

#[test]
fn standard_types_each_word_as_lucene_does() {
    let text = "1.5 a1 ひら カタカナ 한국어 ไทยภาษา ☺ 中";
    let kinds: Vec<(String, &str)> = spans(&Tokenizer::Standard(255), text)
        .into_iter()
        .map(|(word, _, _, kind)| (word, kind))
        .collect();
    let expected = [
        ("1.5", "<NUM>"),
        ("a1", "<ALPHANUM>"),
        ("ひ", "<HIRAGANA>"),
        ("ら", "<HIRAGANA>"),
        ("カタカナ", "<KATAKANA>"),
        ("한국어", "<HANGUL>"),
        ("ไทยภาษา", "<SOUTHEAST_ASIAN>"),
        ("☺", "<EMOJI>"),
        ("中", "<IDEOGRAPHIC>"),
    ];
    let expected: Vec<(String, &str)> = expected
        .iter()
        .map(|&(word, kind)| (word.to_owned(), kind))
        .collect();
    assert_eq!(kinds, expected);
}

/// A word of one script has that script's type, unless something else stands in it.
#[rstest]
#[case("k간", "<ALPHANUM>")]
#[case("간_", "<ALPHANUM>")]
#[case("갛.갛", "<ALPHANUM>")]
#[case("カ_", "<ALPHANUM>")]
#[case("ｶﾞ", "<KATAKANA>")]
fn type_of_a_mixed_word(#[case] word: &str, #[case] kind: &'static str) {
    assert_eq!(
        spans(&Tokenizer::Standard(255), word),
        [(word.to_owned(), 0, word.len(), kind)]
    );
}

#[test]
fn offsets_are_bytes_of_the_text() {
    assert_eq!(
        spans(&Tokenizer::Standard(2), "ä xyz"),
        [
            ("ä".to_owned(), 0, 2, "<ALPHANUM>"),
            ("xy".to_owned(), 3, 5, "<ALPHANUM>"),
            ("z".to_owned(), 5, 6, "<ALPHANUM>"),
        ]
    );
}

#[rstest]
#[case::whitespace(Tokenizer::Whitespace(255), "Ab1 c-D", &["Ab1", "c-D"])]
#[case::letter(Tokenizer::Letter, "Ab1 c-D", &["Ab", "c", "D"])]
#[case::lowercase(Tokenizer::Lowercase, "Ab1 c-D", &["ab", "c", "d"])]
#[case::keyword(Tokenizer::Keyword, "A b", &["A b"])]
#[case::keyword_empty(Tokenizer::Keyword, "", &[""])]
fn character_tokenizers(
    #[case] tokenizer: Tokenizer,
    #[case] text: &str,
    #[case] expected: &[&str],
) {
    let tokens = tokenizer.tokenize(text, &mut Budget::default());
    let words: Vec<&str> = tokens.iter().map(|token| token.text.as_str()).collect();
    assert_eq!(words, expected);
    assert!(tokens.iter().all(|token| token.kind == "word"));
}

#[rstest]
#[case("standard", Some(Tokenizer::Standard(255)))]
#[case("lowercase", Some(Tokenizer::Lowercase))]
#[case("nope", None)]
fn tokenizers_by_name(#[case] name: &str, #[case] expected: Option<Tokenizer>) {
    assert_eq!(Tokenizer::named(name), Ok(expected));
}

#[test]
fn a_tokenizer_that_edgewit_does_not_have() {
    let refusal = Tokenizer::named("uax_url_email").unwrap_err();

    assert_eq!(
        refusal.into_error().reason,
        "tokenizer [uax_url_email] is not supported by Edgewit: see the compatibility page"
    );
}

/// The runs of `thai`, with a `|` between them. More of them are in the compat tests (`analyze_thai.rs`).
#[rstest]
#[case::places("a แมวนอน", &[("a", 0, 1), ("แมว", 2, 11), ("นอน", 11, 20)])]
#[case::no_token("$5 ½ - a", &[("a", 8, 9)])]
fn thai(#[case] text: &str, #[case] expected: &[(&str, usize, usize)]) {
    let thai = Tokenizer::named("thai").unwrap().unwrap();
    let expected: Vec<_> = expected
        .iter()
        .map(|&(word, start, end)| (word.to_owned(), start, end, "word"))
        .collect();

    assert_eq!(spans(&thai, text), expected);
}
