//! Which texts name a locale, as OpenSearch 3.10.1 answers.

use rstest::rstest;

use super::{Locale, SETS, TABLE, language_tag, tag};

#[rstest]
#[case::language("fr", "fr")]
#[case::hyphen("fr-FR", "fr_FR")]
#[case::underscore("fr_FR", "fr_FR")]
#[case::cases("FR-fr", "fr_FR")]
#[case::replaced("iw-IL", "he_IL")]
#[case::replaced_indonesian("in", "id")]
#[case::replaced_yiddish("ji", "yi")]
#[case::three_letters("zzz", "zzz")]
#[case::root("Root", "")]
#[case::empty("", "")]
#[case::separator("-", "")]
#[case::no_country("fr_", "fr")]
#[case::no_language("_fi", "_FI")]
#[case::variant("ca-ES-valencia", "ca_ES_valencia")]
#[case::variant_without_a_country("fr__valencia", "fr__valencia")]
#[case::variant_of_four("de-CH-1996", "de_CH_1996")]
fn tags(#[case] given: &str, #[case] shown: &str) {
    assert_eq!(tag(given).as_deref(), Ok(shown));
}

#[rstest]
#[case("zz", "Unknown language: zz")]
#[case("abcd", "Unknown language: abcd")]
#[case("fr-XX", "Unknown country: XX")]
#[case("fr-xx", "Unknown country: xx")]
#[case("fr-419", "Unknown country: 419")]
#[case("f", "Ill-formed language: f [at index 0]")]
#[case("abcdefghi", "Ill-formed language: abcdefghi [at index 0]")]
#[case("f1", "Ill-formed language: f1 [at index 0]")]
#[case("fr-F1", "Ill-formed region: F1 [at index 0]")]
#[case("fr-FRA", "Ill-formed region: FRA [at index 0]")]
#[case("fr-FR-abcd", "Ill-formed variant: abcd [at index 0]")]
#[case("fr-FR-abc", "Ill-formed variant: abc [at index 0]")]
#[case("fr-FR-abcdefghi", "Ill-formed variant: abcdefghi [at index 0]")]
#[case("fr_FR_abcde-fghij", "Ill-formed variant: abcde-fghij [at index 0]")]
#[case("a-b-c-d", "Locales can have at most 3 parts but got 4: [a, b, c, d]")]
fn no_tags(#[case] given: &str, #[case] reason: &str) {
    assert_eq!(tag(given).unwrap_err(), reason);
}

#[rstest]
#[case("fr", Some("fr_"))]
#[case("FR-ca", Some("fr_CA"))]
#[case("iw-IL", Some("he_IL"))]
#[case("zz-ZZ", Some("zz_ZZ"))]
#[case("es-419", Some("es_419"))]
#[case("de-DE-1996-abcde", Some("de_DE"))]
#[case("", None)]
#[case("f", None)]
#[case("fr_FR", None)]
#[case("fr-", None)]
#[case("sr-Latn", None)]
#[case("de-DE-u-ca-buddhist", None)]
fn language_tags(#[case] given: &str, #[case] shown: Option<&str>) {
    assert_eq!(language_tag(given).as_deref(), shown);
}

/// The whole file is read, and each set of names has a locale.
#[test]
fn every_name_is_there() {
    assert_eq!(TABLE.languages.len(), 188);
    assert_eq!(TABLE.countries.len(), 249);
    assert_eq!(TABLE.names.len(), 394);
    assert!(
        SETS.iter()
            .all(|set| TABLE.names.values().any(|names| *names == set))
    );
}

/// A country that Java has no names for has those of its language, and its own weeks.
#[test]
fn a_locale_is_the_nearest() {
    let (french, here) = (Locale::of("fr"), Locale::of("fr_FI"));
    assert_eq!(french.names, here.names);
    assert_eq!(here.week, Locale::of("fi_FI").week);
    assert_ne!(french.week, here.week);
    assert_ne!(french.names, Locale::of("fr_CA").names);
    assert_eq!(Locale::of("zzz_US"), Locale::ROOT);
}
