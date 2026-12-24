use rstest::rstest;

use super::{Config, Expression, Masks};

fn masks(entries: &[&[&str]], config: Config) -> Masks {
    let grants = entries
        .iter()
        .map(|entries| {
            entries
                .iter()
                .map(|entry| Expression::parse(entry).expect("valid entry"))
                .collect()
        })
        .collect();
    Masks::new(grants, config)
}

const SSN: &str = "123-45-6789";

#[rstest]
#[case::default_blake2b(
    "ssn",
    "b1adc96997acffd4da43a9a51e667c114c3256c6506e3301bbc2b485d947e090"
)]
#[case::sha256(
    "ssn::SHA-256",
    "01a54629efb952287e554eb23ef69c52097a75aecc0e3a93ca0855ab6d7a31a0"
)]
#[case::md5_in_any_case("ssn::md5", "1e87489a7ea3c3492ddaeee9c13f386d")]
#[case::sha3(
    "ssn::SHA3-256",
    "5bb43512c7cb2106e408ed050c8509952f304aa48f1a4ba7ca4231d61455cb43"
)]
#[case::regex("ssn::/[0-9]{3}-[0-9]{2}/::XXX-XX", "XXX-XX-6789")]
#[case::regex_pairs("ssn::/^[0-9]+/::***::/[0-9]+$/::****", "***-45-****")]
#[case::regex_group("ssn::/([0-9]+)-([0-9]+)-([0-9]+)/::$3", "6789")]
fn a_masked_value_follows_its_entry(#[case] entry: &str, #[case] expected: &str) {
    let masked = masks(&[&[entry]], Config::default()).mask("ssn", SSN);
    assert_eq!(masked.as_deref(), Some(expected));
}

#[test]
fn the_legacy_default_puts_the_salt_in_the_personalization() {
    let config = Config::new(super::DEFAULT_SALT, Some("blake2b_legacy_default")).unwrap();
    assert_eq!(
        masks(&[&["ssn"]], config).mask("ssn", SSN).unwrap(),
        "fe40c6f446fae8dbdf18fd01a8318733a946a3e5c76fe7531f629b21eab4b6c5"
    );
}

#[test]
fn another_salt_gives_another_hash() {
    let config = Config::new("changeme-changeme-and-more", None).unwrap();
    let masked = masks(&[&["ssn"]], config).mask("ssn", SSN).unwrap();
    assert_ne!(
        masked,
        "b1adc96997acffd4da43a9a51e667c114c3256c6506e3301bbc2b485d947e090"
    );
}

#[test]
fn a_default_digest_applies_to_entries_without_their_own() {
    let config = Config::new(super::DEFAULT_SALT, Some("SHA-256")).unwrap();
    assert_eq!(
        masks(&[&["ssn"]], config).mask("ssn", SSN).unwrap(),
        "01a54629efb952287e554eb23ef69c52097a75aecc0e3a93ca0855ab6d7a31a0"
    );
}

#[rstest]
#[case::exact("ssn", true)]
#[case::keyword_subfield("ssn.keyword", true)]
#[case::wildcard_child("address.city", true)]
#[case::other("name", false)]
#[case::regex_pattern("card_number", true)]
fn fields_are_matched_by_pattern(#[case] path: &str, #[case] masked: bool) {
    let masks = masks(
        &[&["ssn", "address.*"], &["/card_.*/::SHA-1"]],
        Config::default(),
    );
    assert_eq!(masks.masks(path), masked);
    assert_eq!(masks.mask(path, "x").is_some(), masked);
}

#[rstest]
#[case::itself("flat", true)]
#[case::a_field_inside("flat.secret", true)]
#[case::deep_inside("flat.a.b", true)]
#[case::patterns_inside("flat.*", true)]
#[case::patterns_from_its_start("fl*", true)]
#[case::one_letter("fla?.x", true)]
#[case::regex("/other/", true)]
#[case::another("flats", false)]
#[case::above("fla", false)]
#[case::patterns_of_others("flats*", false)]
fn an_object_may_have_masked_fields(#[case] entry: &str, #[case] expected: bool) {
    assert_eq!(
        masks(&[&["name", entry]], Config::default()).masks_in("flat"),
        expected
    );
}

#[test]
fn the_first_grant_that_names_a_field_decides() {
    let masks = masks(&[&["ssn::/.*/::A"], &["ssn::/.*/::B"]], Config::default());
    assert_eq!(masks.mask("ssn", "1").unwrap(), "A");
}

#[rstest]
#[case::unknown_algorithm("ssn::WHIRLPOOL", "Invalid algorithm WHIRLPOOL")]
#[case::regex_without_slashes("ssn::[0-9]::X", "A regular expression needs to be wrapped in /.../")]
#[case::regex_without_replacement(
    "ssn::/a/::b::/c/",
    "A field masking expression must have the form 'field_name', 'field_name::algorithm', \
     'field_name::regex::replacement' or 'field_name::(regex::replacement)+'"
)]
fn bad_entries_are_refused(#[case] entry: &str, #[case] reason: &str) {
    assert_eq!(Expression::parse(entry).unwrap_err(), reason);
}

#[test]
fn a_short_salt_is_refused() {
    assert_eq!(
        Config::new("short", None).unwrap_err(),
        "the compliance salt must contain at least 16 bytes"
    );
}
