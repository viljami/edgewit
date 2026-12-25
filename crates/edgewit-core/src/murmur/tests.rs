use rstest::rstest;

use super::*;

// Reference values of MurmurHash3_x64_128 with seed 0, as Guava and OpenSearch compute them.
#[rstest]
#[case::empty("", (0, 0))]
#[case::short("hello", (0xcbd8_a7b3_41bd_9b02, 0x5b1e_906a_48ae_1d19))]
#[case::one_block_and_a_tail(
    "The quick brown fox jumps over the lazy dog",
    (0xe34b_bc7b_bc07_1b6c, 0x7a43_3ca9_c49a_9347)
)]
fn murmur3_matches_the_reference(#[case] text: &str, #[case] expected: (u64, u64)) {
    assert_eq!(murmur3(text.as_bytes()), expected);
}
