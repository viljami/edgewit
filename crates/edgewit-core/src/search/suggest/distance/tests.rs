use rstest::rstest;

use super::*;

/// The scores of the options that OpenSearch 3.10.1 suggests for the second word.
#[rstest]
#[case::two_letters("levenshtein", "martha", "marhta", 0.666_666_6)]
#[case::a_letter_less("levenshtein", "catalogue", "catalog", 0.777_777_8)]
#[case::nothing_in_place("levenshtein", "ab", "ba", 0.0)]
#[case::swapped("jaro_winkler", "martha", "marhta", 0.961_111_07)]
#[case::no_letter_near("jaro_winkler", "ab", "ba", 0.0)]
#[case::one_letter_near("jaro_winkler", "duane", "dwayne", 0.840_000_03)]
#[case::a_shared_start("jaro_winkler", "ab", "acbd", 0.849_999_96)]
#[case::a_long_word("jaro_winkler", "catalogue", "catalog", 0.977_777_8)]
#[case::the_longer_first("jaro_winkler", "cat", "crate", 0.879_999_94)]
#[case::pairs("ngram", "duane", "dwayne", 0.583_333_4)]
#[case::pairs_swapped("ngram", "crate", "cart", 0.399_999_98)]
#[case::pairs_of_a_start("ngram", "ab", "acbd", 0.375)]
#[case::no_pair("ngram", "ab", "ba", 0.0)]
fn words_are_as_alike_as_in_opensearch(
    #[case] name: &str,
    #[case] word: &str,
    #[case] other: &str,
    #[case] expected: f32,
) {
    let distance = Distance::parse(name, name).unwrap();
    let got = distance.between(other, word).unwrap();
    assert!((got - expected).abs() < 1e-6, "{got}");
}

/// Lucene's `NGramDistance` counts the equal letters of a word shorter than a pair.
#[rstest]
#[case::same("a", "a", 1.0)]
#[case::start("a", "ab", 0.5)]
#[case::other("b", "ab", 0.0)]
#[case::the_longer_first("abcd", "a", 0.25)]
fn a_word_without_a_pair_counts_its_letter(
    #[case] word: &str,
    #[case] other: &str,
    #[case] expected: f32,
) {
    let got = Distance::Pairs.between(word, other).unwrap();
    assert!((got - expected).abs() < f32::EPSILON, "{got}");
}
