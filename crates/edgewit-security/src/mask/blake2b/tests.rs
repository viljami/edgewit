use rstest::rstest;

use super::{super::hex, hash256};

const SALT: &[u8; 16] = b"e1ukloTsQlOgPquJ";
const NONE: &[u8; 16] = &[0; 16];

// Expected digests from Python's hashlib.blake2b(digest_size=32, salt=…, person=…).
#[rstest]
#[case::empty(b"".to_vec(), "cecc9deb0f9770e3c6b9f7bae96304e6c34793b14d2d647c3b8a938df2eaf179")]
#[case::abc(b"abc".to_vec(), "de8c571c0b202130cacc39613fdb5754ca4b6b51abfa91f1ab4a22afafd34d5a")]
#[case::ssn(b"123-45-6789".to_vec(), "b1adc96997acffd4da43a9a51e667c114c3256c6506e3301bbc2b485d947e090")]
#[case::several_blocks(
    (0..=255_u8).cycle().take(768).collect(),
    "4c5322e19e907415cdd4a322408c5bf770cbf00e9257c83d693740c19d7b6c80"
)]
fn salted_digests_match_the_reference(#[case] input: Vec<u8>, #[case] expected: &str) {
    assert_eq!(hex(&hash256(&input, SALT, NONE)), expected);
}

#[rstest]
#[case::abc(b"abc".to_vec(), "5913f408d1e2459924b4f74acc1405a6bb80b300c89a34c95dbc07b9a3a1e2db")]
#[case::several_blocks(
    (0..=255_u8).cycle().take(768).collect(),
    "dcf131332b85536663c96782bdc245d16a39d2222bebca790fd4c9f414feca40"
)]
fn personalized_digests_match_the_reference(#[case] input: Vec<u8>, #[case] expected: &str) {
    assert_eq!(hex(&hash256(&input, NONE, SALT)), expected);
}

#[test]
fn a_plain_digest_matches_the_reference() {
    assert_eq!(
        hex(&hash256(b"abc", NONE, NONE)),
        "bddd813c634239723171ef3fee98579b94964e3bb1cb3e427262c8c068d52319"
    );
}
