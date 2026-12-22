//! The analyzers against tokens OpenSearch 3.10.1's `_analyze` returned for the same text.

use rstest::rstest;

use super::{Analyzer, Token};

fn texts(tokens: &[Token]) -> Vec<&str> {
    tokens.iter().map(|token| token.text.as_str()).collect()
}

#[rstest]
#[case::words_lowercased("The QUICK brown fox", &["the", "quick", "brown", "fox"])]
#[case::apostrophes_and_acronyms("Dogs don't U.S.A. 3.14", &["dogs", "don't", "u.s.a", "3.14"])]
#[case::hyphens_and_email("e-mail foo@bar.com x_y", &["e", "mail", "foo", "bar.com", "x_y"])]
#[case::ideographs_alone("日本語のテキスト", &["日", "本", "語", "の", "テキスト"])]
#[case::southeast_asian_runs("ไทย ภาษา", &["ไทย", "ภาษา"])]
#[case::emoji_kept("ok 😀 👍🏽", &["ok", "😀", "👍🏽"])]
#[case::other_numbers_dropped("Ⅷ ① ２０２４", &["ⅷ", "２０２４"])]
#[case::dotted_i("İstanbul", &["istanbul"])]
#[case::punctuation_only("-- !! ..", &[])]
fn standard_splits_on_unicode_word_boundaries(#[case] text: &str, #[case] expected: &[&str]) {
    assert_eq!(texts(&Analyzer::Standard.analyze(text)), expected);
}

#[test]
fn standard_splits_words_over_255_chars() {
    let tokens = Analyzer::Standard.analyze(&"x".repeat(300));

    let lengths: Vec<usize> = tokens.iter().map(|token| token.text.len()).collect();
    assert_eq!(lengths, [255, 45]);
}

#[rstest]
#[case::simple(Analyzer::Simple, "Don't stop 3 times-Ⅷ", &["don", "t", "stop", "times"])]
#[case::whitespace(Analyzer::Whitespace, "Keep CASE\tand-punct.", &["Keep", "CASE", "and-punct."])]
#[case::keyword(Analyzer::Keyword, "One Whole Value", &["One Whole Value"])]
#[case::stop(Analyzer::Stop, "The fox AND the dog", &["fox", "dog"])]
#[case::english(Analyzer::English, "The dog's Running", &["dog", "run"])]
#[case::finnish(Analyzer::Finnish, "Taloissamme ja 2000", &["talo", "2000"])]
fn other_analyzers(#[case] analyzer: Analyzer, #[case] text: &str, #[case] expected: &[&str]) {
    assert_eq!(texts(&analyzer.analyze(text)), expected);
}

#[test]
fn stop_words_leave_position_gaps() {
    let positions: Vec<u32> = Analyzer::Stop
        .analyze("the fox and a dog")
        .iter()
        .map(|token| token.position)
        .collect();

    assert_eq!(positions, [1, 4]);
}

#[rstest]
#[case("standard", Some(Analyzer::Standard))]
#[case("stop", Some(Analyzer::Stop))]
#[case("english", Some(Analyzer::English))]
#[case("finnish", Some(Analyzer::Finnish))]
#[case("german", None)]
fn analyzers_by_name(#[case] name: &str, #[case] expected: Option<Analyzer>) {
    assert_eq!(Analyzer::named(name), expected);
    if let Some(analyzer) = expected {
        assert_eq!(analyzer.name(), name);
    }
}

#[test]
fn opensearch_only_names_are_not_edgewit_analyzers() {
    assert!(Analyzer::opensearch_only("german"));
    assert!(Analyzer::named("german").is_none());
    assert!(!Analyzer::opensearch_only("standard"));
    assert!(!Analyzer::opensearch_only("nope"));
}

#[test]
fn lists_of_stop_words_are_sorted() {
    assert!(super::stop_words::FINNISH.is_sorted());
    assert!(super::filter::ENGLISH_STOP_WORDS.is_sorted());
}
