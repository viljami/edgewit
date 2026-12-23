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

/// Lucene's stemmers are older than the Snowball crate's: `evening` is a word of its own since, for one.
#[rstest]
#[case(Stemmer::OlderEnglish, "evenings", "even")]
#[case(Stemmer::OlderEnglish, "generously", "generous")]
#[case(Stemmer::OlderGerman, "häuser", "haus")]
#[case(Stemmer::OlderFrench, "continuellement", "continuel")]
#[case(Stemmer::OlderSpanish, "caballos", "caball")]
#[case(Stemmer::OlderTurkish, "kitaplar", "kitap")]
fn older_stemmers(#[case] stemmer: Stemmer, #[case] word: &str, #[case] stem: &str) {
    assert_eq!(stemmer.stem(word), stem);
}
