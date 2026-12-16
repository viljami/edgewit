use rstest::rstest;

use super::{hash, routing_num_shards, shard_of};

/// The known values of OpenSearch's `Murmur3HashFunctionTests`.
#[rstest]
#[case::four_chars("hell", 0x5a0c_b7c3_u32)]
#[case::five_chars("hello", 0xd7c3_1989)]
#[case::seven_chars("hello w", 0x22ab_2984)]
#[case::eight_chars("hello wo", 0xdf0c_a123)]
#[case::nine_chars("hello wor", 0xe774_4d61)]
#[case::sentence("The quick brown fox jumps over the lazy dog", 0xe07d_b09c)]
#[case::other_sentence("The quick brown fox jumps over the lazy cog", 0x4e63_d2ad)]
fn hash_matches_opensearch(#[case] routing: &str, #[case] expected: u32) {
    assert_eq!(hash(routing), i32::from_ne_bytes(expected.to_ne_bytes()));
}

#[rstest]
#[case::one(1, 1024)]
#[case::two(2, 1024)]
#[case::three(3, 768)]
#[case::five(5, 640)]
#[case::eight(8, 1024)]
#[case::max(1024, 2048)]
fn routing_shards_follow_opensearch_default(#[case] shards: u32, #[case] expected: u32) {
    assert_eq!(routing_num_shards(shards), expected);
}

#[test]
fn one_shard_holds_everything() {
    for id in ["a", "b", "1", "something longer", ""] {
        assert_eq!(shard_of(id, 1), 0);
    }
}

#[test]
fn every_shard_is_in_range_and_used() {
    let mut seen = [false; 3];
    for n in 0..300 {
        let shard = shard_of(&n.to_string(), 3);
        assert!(shard < 3);
        seen[usize::try_from(shard).unwrap()] = true;
    }
    assert_eq!(seen, [true; 3]);
}
