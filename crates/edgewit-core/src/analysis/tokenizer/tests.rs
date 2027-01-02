//! Tokenizers against what OpenSearch 3.10.1's `_analyze` returned for the same text.

use rstest::rstest;

use super::{Tokenizer, boundaries, tables::STANDARD};
use crate::analysis::{budget::Budget, params::Params};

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
#[case("classic", Some(Tokenizer::Classic(255)))]
#[case("uax_url_email", Some(Tokenizer::UrlEmail(255)))]
#[case("nope", None)]
fn tokenizers_by_name(#[case] name: &str, #[case] expected: Option<Tokenizer>) {
    assert_eq!(Tokenizer::named(name), Ok(expected));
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

/// What the scanner says is a token, of each type. More of them are in the compat tests (`analysis_scanners.rs`).
#[rstest]
#[case::mail("uax_url_email", "x@y.com", &[("x@y.com", 0, 7, "<EMAIL>")])]
#[case::url("uax_url_email", "é http://a.b/c", &[("é", 0, 2, "<ALPHANUM>"), ("http://a.b/c", 3, 15, "<URL>")])]
#[case::host("uax_url_email", "example.com é", &[("example.com", 0, 11, "<URL>"), ("é", 12, 14, "<ALPHANUM>")])]
#[case::host_with_a_dot("uax_url_email", "example.com. a", &[("example.com.", 0, 12, "<URL>"), ("a", 13, 14, "<ALPHANUM>")])]
#[case::host_and_punctuation("uax_url_email", "example.com!a", &[("example.com", 0, 11, "<URL>"), ("a", 12, 13, "<ALPHANUM>")])]
#[case::no_host("uax_url_email", "a.com-b x.com", &[("a.com", 0, 5, "<ALPHANUM>"), ("b", 6, 7, "<ALPHANUM>"), ("x.com", 8, 13, "<URL>")])]
#[case::mailto("uax_url_email", "mailto:x@y.com", &[("mailto", 0, 6, "<ALPHANUM>"), ("x@y.com", 7, 14, "<EMAIL>")])]
#[case::words("classic", "é's 中 a", &[("é's", 0, 4, "<APOSTROPHE>"), ("中", 5, 8, "<CJ>"), ("a", 9, 10, "<ALPHANUM>")])]
#[case::hosts("classic", "a@b.c a.b-c. 1.5", &[("a@b.c", 0, 5, "<EMAIL>"), ("a.b", 6, 9, "<HOST>"), ("c", 10, 11, "<ALPHANUM>"), ("1.5", 13, 16, "<HOST>")])]
#[case::host_without_its_dot("classic", "ab.c. x", &[("ab.c", 0, 5, "<HOST>"), ("x", 6, 7, "<ALPHANUM>")])]
#[case::acronyms("classic", "U.S.A. AT&T 1,5", &[("U.S.A.", 0, 6, "<ACRONYM>"), ("AT&T", 7, 11, "<COMPANY>"), ("1,5", 12, 15, "<NUM>")])]
fn addresses(
    #[case] tokenizer: &str,
    #[case] text: &str,
    #[case] expected: &[(&str, usize, usize, &'static str)],
) {
    let tokenizer = Tokenizer::named(tokenizer).unwrap().unwrap();
    let expected: Vec<_> = expected
        .iter()
        .map(|&(word, start, end, kind)| (word.to_owned(), start, end, kind))
        .collect();

    assert_eq!(spans(&tokenizer, text), expected);
}

/// `classic` leaves longer words out, and their positions stay empty.
#[test]
fn classic_counts_the_words_it_leaves_out() {
    let list = Tokenizer::Classic(3).tokenize("abc abcd é", &mut Budget::default());
    let found: Vec<_> = list
        .iter()
        .map(|token| (token.text.as_str(), token.position))
        .collect();
    assert_eq!(found, [("abc", 0), ("é", 2)]);
}

#[test]
fn the_longest_token_of_a_definition() {
    for (kind, expected) in [
        ("classic", Tokenizer::Classic(4)),
        ("uax_url_email", Tokenizer::UrlEmail(4)),
    ] {
        let settings = serde_json::json!({"max_token_length": 4});
        let params = Params::new(settings.as_object().unwrap());
        assert_eq!(Tokenizer::define(kind, &params, 1), Ok(Some(expected)));
    }
}

/// The quick way for plain words finds what Lucene's rules do, in every text of up to four of these characters.
#[rstest]
#[case::whole_words(255)]
#[case::words_of_two_characters(2)]
#[case::words_of_one_character(1)]
fn plain_words_are_those_of_the_rules(#[case] max: usize) {
    let characters = [
        'a', '7', ' ', '\t', '-', '.', ',', ':', ';', '\'', '"', '_', '\u{301}', 'é', '中', '😀',
        'א',
    ];
    let mut texts = vec![String::new()];
    let mut from = 0;
    for _ in 0..4 {
        let shorter = from..texts.len();
        from = texts.len();
        for at in shorter {
            texts.extend(characters.map(|next| format!("{}{next}", texts[at])));
        }
    }
    texts.push("GET /images/hm_bg.jpg HTTP/1.0 said it's 3.5, or 3 . 5".to_owned());
    for text in texts {
        assert_eq!(
            boundaries::standard(&text, max),
            boundaries::spans(&STANDARD, &text, max),
            "{text:?}"
        );
    }
}

/// An index refuses a token that is too long, so the first of them stands for those after it.
#[rstest]
#[case::forwards(false, &[1, 40_002])]
#[case::backwards(true, &[40_002, 1])]
fn a_path_has_one_token_that_is_too_long(#[case] reverse: bool, #[case] lengths: &[usize]) {
    let settings = serde_json::json!({"reverse": reverse});
    let params = Params::new(settings.as_object().unwrap());
    let paths = Tokenizer::define("path_hierarchy", &params, 1);
    let long = "b".repeat(40_000);
    let text = format!("a/{long}/{long}/c");
    let found: Vec<usize> = spans(&paths.unwrap().unwrap(), &text)
        .iter()
        .map(|(token, ..)| token.len())
        .collect();
    assert_eq!(found, lengths);
}
