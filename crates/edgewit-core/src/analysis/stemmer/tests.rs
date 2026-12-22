//! Stems against those of OpenSearch 3.10.1's `stemmer` filter.

use rstest::rstest;

use super::Stemmer;

/// Words in `-ers`, where Snowball's own stemmer now differs: the endings that follow, and where they start to count.
#[rstest]
#[case("ders", "der")]
#[case("oers", "oer")]
#[case("ers", "ers")]
#[case("igers", "iger")]
#[case("tvers", "tver")]
#[case("oikovers", "oikov")]
#[case("tryllevers", "tryllev")]
#[case("heters", "het")]
#[case("vennligers", "venn")]
#[case("kommers", "komm")]
fn norwegian_ers(#[case] word: &str, #[case] stem: &str) {
    assert_eq!(Stemmer::Norwegian.stem(word), stem);
}

/// Vowels that Lucene's stemmer takes for consonants.
#[rstest]
#[case("òrper", "òrper")]
#[case("fólge", "fólge")]
#[case("lêspeen", "lêspeen")]
#[case("fôrene", "fôren")]
fn norwegian_accents(#[case] word: &str, #[case] stem: &str) {
    assert_eq!(Stemmer::Norwegian.stem(word), stem);
}

#[rstest]
#[case("kind", "kinder", true)]
#[case("fietsen", "fiets", false)]
fn dutch_given_stems(#[case] word: &str, #[case] stem: &str, #[case] given: bool) {
    assert_eq!(Stemmer::Dutch.stem(word), stem);
    assert_eq!(Stemmer::Dutch.is_given(word), given);
}
