use rstest::rstest;

use super::*;

/// As the plugin's `getNumTargetShards`.
#[rstest]
#[case::as_asked(Shards::Count(2), 4, 0, 2)]
#[case::the_next_divisor_below(Shards::Count(5), 12, 0, 4)]
#[case::more_than_there_are(Shards::Count(8), 4, 0, 4)]
#[case::of_a_prime_number(Shards::Count(4), 5, 0, 1)]
#[case::half(Shards::Share(0.5), 4, 0, 2)]
#[case::a_third_of_eight(Shards::Share(0.34), 8, 0, 2)]
#[case::less_than_one(Shards::Share(0.1), 4, 0, 1)]
#[case::small_enough_for_one(Shards::Size(100), 4, 100, 1)]
#[case::too_large_for_one(Shards::Size(100), 4, 101, 2)]
#[case::the_next_divisor_above(Shards::Size(100), 4, 201, 4)]
#[case::too_large_for_all(Shards::Size(100), 4, 900, 4)]
#[case::empty(Shards::Size(100), 4, 0, 1)]
fn a_copy_has_a_divisor_of_the_shards(
    #[case] asked: Shards,
    #[case] own: u32,
    #[case] bytes: u64,
    #[case] shards: u32,
) {
    assert_eq!(asked.of(own, bytes), shards);
}

#[rstest]
#[case(1 << 31, 1, false)]
#[case((1 << 31) + 1, 1, true)]
#[case(1 << 32, 2, false)]
#[case((1 << 32) + 2, 2, true)]
fn a_shard_has_at_most_two_billion_documents(
    #[case] docs: u64,
    #[case] shards: u32,
    #[case] is_too_full: bool,
) {
    assert_eq!(super::is_too_full(docs, shards), is_too_full);
}
