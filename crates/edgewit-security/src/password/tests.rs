//! Password hashes and the policy for new passwords.

use rstest::rstest;

use super::{Policy, Refusal, Shape, Strength, hash, is_supported, sign, verify};
use crate::fixtures::{HASH, PASSWORD};

#[test]
fn a_bcrypt_hash_checks_its_password_only() {
    assert!(verify(PASSWORD, HASH));
    assert!(!verify("wrong-password", HASH));
}

#[test]
fn an_opensearch_2y_hash_reads() {
    // `$2y$`, as OpenSearch's hash.sh writes it, with 12 rounds.
    let opensearch = "$2y$12$DcXuHTPttyEEtw/am9.fru4ypbpltQfKsPuuXZNs9okO.LiPWz0qq";

    assert!(is_supported(opensearch));
    assert!(verify(PASSWORD, opensearch));
}

#[rstest]
#[case::empty("")]
#[case::plain_text("test-password")]
#[case::pbkdf2("$3$600000$c2FsdA==$aGFzaA==")]
fn a_hash_that_is_not_bcrypt_is_not_supported_and_matches_nothing(#[case] hash: &str) {
    assert!(!is_supported(hash));
    assert!(!verify(PASSWORD, hash));
}

#[test]
fn a_new_hash_is_bcrypt_with_12_rounds() {
    let new = hash("Correct-Horse-Battery-9").expect("hash");

    assert!(new.starts_with("$2b$12$"), "{new}");
    assert!(verify("Correct-Horse-Battery-9", &new));
}

#[rstest]
#[case::strong("kirk", "Correct-Horse-Battery-9", Ok(()))]
#[case::empty("kirk", "", Err(Refusal::TooShort))]
#[case::weak("kirk", "password1", Err(Refusal::Weak))]
#[case::like_the_name("captainkirk", "captainkirk-Zq9#4f", Err(Refusal::SimilarToUserName))]
fn the_default_policy_wants_a_strong_password(
    #[case] user: &str,
    #[case] password: &str,
    #[case] expected: Result<(), Refusal>,
) {
    assert_eq!(Policy::default().check(user, password), expected);
}

#[test]
fn a_minimum_length_and_a_maximum_apply() {
    let policy = Policy {
        min_length: Some(30),
        strength: Strength::Fair,
        shape: None,
    };

    assert_eq!(
        policy.check("kirk", "Correct-Horse-Battery-9"),
        Err(Refusal::TooShort)
    );
    assert_eq!(
        policy.check("kirk", &"x7".repeat(51)),
        Err(Refusal::TooLong)
    );
}

/// The shape is asked after the length and before the score.
#[rstest]
#[case::fitting("kirk", "Correct-Horse-Battery-9", Ok(()))]
#[case::too_short("kirk", "", Err(Refusal::TooShort))]
#[case::another_shape(
    "kirk",
    "correct-Horse-Battery-9",
    Err(Refusal::Misshapen("must start with a C"))
)]
#[case::weak("kirk", "C", Err(Refusal::Weak))]
fn a_password_has_the_asked_shape(
    #[case] user: &str,
    #[case] password: &str,
    #[case] expected: Result<(), Refusal>,
) {
    let shape = Shape {
        fits: Box::new(|password| password.starts_with('C')),
        message: "must start with a C".to_owned(),
    };
    assert_eq!(format!("{shape:?}"), r#"Shape("must start with a C")"#);
    let policy = Policy {
        shape: Some(Box::leak(Box::new(shape))),
        ..Policy::default()
    };

    let checked = policy.check(user, password);

    assert_eq!(checked, expected);
    if let Err(refusal @ Refusal::Misshapen(_)) = checked {
        assert_eq!(refusal.to_string(), "must start with a C");
    }
}

#[test]
fn refusals_read_as_opensearch_words_them() {
    assert_eq!(Refusal::Weak.to_string(), "Weak password");
    assert_eq!(
        Refusal::SimilarToUserName.to_string(),
        "Password is similar to user name"
    );
}

#[test]
fn every_letter_and_digit_is_equally_likely() {
    let mut counts = std::collections::BTreeMap::new();
    for sign in (0..=u8::MAX).filter_map(sign) {
        *counts.entry(sign).or_insert(0) += 1;
    }
    assert_eq!(counts.len(), 62);
    assert!(counts.values().all(|count| *count == 4), "{counts:?}");
}
