//! Stems against those of OpenSearch 3.10.1's `stemmer` filter.

use rstest::rstest;
use waken_snowball::Algorithm;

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

/// The words of each stemmer in `tests/stems.txt`, which the compat tests hold against OpenSearch.
#[rstest]
#[case::german("german_stem", Stemmer::Caumanns)]
#[case::krovetz("kstem", Stemmer::Krovetz)]
#[case::finnish("light_finnish", Stemmer::LightFinnish)]
#[case::hungarian("light_hungarian", Stemmer::LightHungarian)]
#[case::norwegian("light_norwegian", Stemmer::LightNorwegian)]
#[case::nynorsk("light_nynorsk", Stemmer::LightNynorsk)]
#[case::russian("light_russian", Stemmer::LightRussian)]
#[case::swedish("light_swedish", Stemmer::LightSwedish)]
#[case::minimal_english("minimal_english", Stemmer::MinimalEnglish)]
#[case::minimal_french("minimal_french", Stemmer::MinimalFrench)]
#[case::minimal_galician("minimal_galician", Stemmer::MinimalGalician)]
#[case::minimal_german("minimal_german", Stemmer::MinimalGerman)]
#[case::minimal_norwegian("minimal_norwegian", Stemmer::MinimalNorwegian)]
#[case::minimal_nynorsk("minimal_nynorsk", Stemmer::MinimalNynorsk)]
#[case::minimal_portuguese("minimal_portuguese", Stemmer::MinimalPortuguese)]
#[case::plural_english("plural_english", Stemmer::PluralEnglish)]
#[case::portuguese("portuguese_rslp", Stemmer::PortugueseRslp)]
fn stems_of_a_list(#[case] name: &str, #[case] stemmer: Stemmer) {
    let header = format!("[{name}]");
    let lines = include_str!("tests/stems.txt").lines();
    let words = lines.skip_while(|line| *line != header).skip(1);
    let mut count = 0;
    for line in words.take_while(|line| !line.starts_with('[')) {
        let (word, stem) = line.split_once(' ').unwrap();
        assert_eq!(stemmer.stem(word), stem, "{word}");
        count += 1;
    }
    assert!(count > 10);
}

/// In Java a vowel sign is no letter, so two of them stay.
#[rstest]
#[case::vowel_signs(Stemmer::MinimalFrench, "ঊিহইতেে", "ঊিহইতেে")]
#[case::letters(Stemmer::MinimalFrench, "ঊিহইতকক", "ঊিহইতক")]
#[case::a_digit(Stemmer::Brazilian, "ab1ares", "ab1ares")]
#[case::beyond_the_first_plane(Stemmer::Brazilian, "𐐨abares", "𐐨abares")]
#[case::upper_case(Stemmer::Krovetz, "Boxes", "Boxes")]
#[case::fifty_letters(
    Stemmer::Krovetz,
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaness",
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaness"
)]
#[case::fewer_letters(
    Stemmer::Krovetz,
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaness",
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
)]
#[case::hyphen(Stemmer::Caumanns, "Haus-Tiere", "haus-tiere")]
#[case::capital(Stemmer::Caumanns, "Tiere", "tier")]
fn words_at_the_limits(#[case] stemmer: Stemmer, #[case] word: &str, #[case] stem: &str) {
    assert_eq!(stemmer.stem(word), stem);
}

#[rstest]
#[case::german("german2", Some(Stemmer::OlderGerman))]
#[case::yiddish("yiddish", Some(Stemmer::Snowball(Algorithm::Yiddish)))]
#[case::any_case("LIGHT_english", Some(Stemmer::Krovetz))]
#[case::snowball_in_any_case("DANISH", Some(Stemmer::Snowball(Algorithm::Danish)))]
#[case::a_class("nepali", Some(Stemmer::Snowball(Algorithm::Nepali)))]
#[case::a_class_in_another_case("NEPALI", None)]
#[case::no_underscore("minimalgalician", None)]
fn languages_of_the_stemmer_filter(#[case] name: &str, #[case] stemmer: Option<Stemmer>) {
    assert_eq!(super::named::of_stemmer(name).ok(), stemmer);
}
