use rstest::rstest;

use super::{Placement, document_shard, hash, routing_num_shards};

/// The shard of `id` in an index of `shards` shards.
fn shard_of(id: &str, shards: u32) -> u32 {
    Placement::new(shards).shard(id, None)
}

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

#[test]
fn a_custom_routing_places_a_document_and_empty_is_none() {
    let mut meta = crate::catalog::IndexMeta::new("logs").unwrap();
    meta.settings.number_of_shards = 3;
    assert_eq!(
        document_shard(&meta, "1", Some("a")).unwrap(),
        shard_of("a", 3)
    );
    assert_eq!(
        document_shard(&meta, "1", Some("")).unwrap(),
        shard_of("1", 3)
    );
    assert_eq!(document_shard(&meta, "1", None).unwrap(), shard_of("1", 3));
}

#[test]
fn a_required_routing_refuses_a_document_without_one() {
    let mut meta = crate::catalog::IndexMeta::new("logs").unwrap();
    meta.mappings.routing_required = true;
    let error = document_shard(&meta, "7", None).unwrap_err();
    assert_eq!(error.kind, crate::error::ErrorKind::RoutingMissingException);
    assert_eq!(error.reason, "routing is required for [logs]/[7]");
    assert_eq!(error.index_uuid.as_deref(), Some("_na_"));
    assert_eq!(document_shard(&meta, "7", Some("r")).unwrap(), 0);
}

#[rstest]
#[case::one("a", vec![shard_of("a", 5)])]
#[case::several_sorted_once("a,b,a", {
    let mut shards = vec![shard_of("a", 5), shard_of("b", 5)];
    shards.sort_unstable();
    shards.dedup();
    shards
})]
#[case::empty_values_skipped(",,", vec![])]
fn a_search_routing_reaches_the_shards_of_its_values(
    #[case] routing: &str,
    #[case] expected: Vec<u32>,
) {
    assert_eq!(Placement::new(5).reached(routing), expected);
}

/// In a partitioned index each document is on one of the shards that a search with its routing reads.
#[test]
fn a_partition_holds_every_document_of_its_routing() {
    let placement = Placement {
        shards: 4,
        routing_shards: 8,
        partition: 3,
    };
    let mut used: Vec<u32> = (0..100)
        .map(|id| placement.shard(&id.to_string(), Some("t0")))
        .collect();
    used.sort_unstable();
    used.dedup();
    assert_eq!(used, placement.reached("t0"));
    assert_eq!(used, [2, 3]);
}
