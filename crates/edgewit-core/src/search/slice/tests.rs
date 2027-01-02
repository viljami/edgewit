use rstest::rstest;

use super::{ID, Part, SEED, Slice, encode_id, floor_mod, mix, murmur3, on_shard, parse};

/// The `_id`s of a one-shard index in each of three slices, as OpenSearch 3.10.1 splits them.
#[test]
fn ids_hash_into_the_slices_opensearch_gives() {
    let slices: Vec<Vec<&str>> = (0..3)
        .map(|slice| {
            [
                "0", "1", "2", "12", "15", "abc", "hello", "AAAA", "x-y_z", "a b",
            ]
            .into_iter()
            .filter(|id| floor_mod(i64::from(murmur3(&encode_id(id), SEED)), 3) == slice)
            .collect()
        })
        .collect();
    assert_eq!(
        slices,
        [
            vec!["0", "2", "12"],
            vec!["1", "15", "abc", "AAAA", "x-y_z"],
            vec!["hello", "a b"],
        ]
    );
}

/// Numeric values of a one-shard index in each of three slices, as OpenSearch 3.10.1 splits them.
#[test]
fn numbers_mix_into_the_slices_opensearch_gives() {
    let slice = |n: i64| floor_mod(i64::from(mix(n)), 3);
    assert_eq!([0, 12, 15, 2, 8].map(slice), [0; 5]);
    assert_eq!([13, 14, 6, 9, 100].map(slice), [1; 5]);
    assert_eq!([1, 3, 4, 5, 7].map(slice), [2; 5]);
}

#[rstest]
#[case::one_shard(0, 3, 0, 1, Part::Docs(0, 3))]
#[case::fewer_slices_than_shards(0, 2, 2, 3, Part::All)]
#[case::other_shard(1, 2, 2, 3, Part::None)]
#[case::shard_split_in_two(3, 5, 0, 3, Part::Docs(1, 2))]
#[case::shard_of_one_slice(2, 5, 2, 3, Part::All)]
#[case::slice_of_another_shard(2, 5, 0, 3, Part::None)]
fn a_shard_holds_its_part(
    #[case] id: i64,
    #[case] max: i64,
    #[case] shard: i64,
    #[case] shards: i64,
    #[case] part: Part,
) {
    assert_eq!(on_shard(id, max, shard, shards), part);
}

#[test]
fn ids_encode_as_opensearch_indexes_them() {
    assert_eq!(encode_id("123"), [0xfe, 0x12, 0x3f]);
    assert_eq!(encode_id("a b"), [0xff, b'a', b' ', b'b']);
    assert_eq!(encode_id("AAAA"), [0, 0, 0]);
}

#[rstest]
#[case::half(0, 2, &[0, 2])]
#[case::other_half(1, 2, &[1, 3])]
#[case::more_slices_than_shards(5, 8, &[1])]
#[case::no_max(0, -1, &[0, 1, 2, 3])]
#[case::no_id(-1, 2, &[])]
fn a_slice_reads_these_of_four_shards(#[case] id: i64, #[case] max: i64, #[case] read: &[usize]) {
    let field = ID.to_owned();
    let slice = Slice { id, max, field };
    let places: Vec<usize> = (0..4).filter(|place| slice.reads(*place, 4)).collect();
    assert_eq!(places, read);
}

#[rstest]
#[case::max_last(r#"{"id": 1, "max": 2}"#, Ok((1, 2)))]
#[case::id_last(r#"{"max": 2, "id": 1}"#, Ok((1, 2)))]
#[case::small_max_last(
    r#"{"id": 2, "max": 2}"#,
    Err("[1:28] [slice] failed to parse field [max]")
)]
#[case::large_id_last(
    r#"{"max": 2, "id": 2}"#,
    Err("[1:28] [slice] failed to parse field [id]")
)]
fn a_slice_is_read_in_either_order(
    #[case] slice: &str,
    #[case] expected: Result<(i64, i64), &str>,
) {
    let node = crate::json_tree::parse(&format!(r#"{{"slice": {slice}}}"#)).unwrap();
    let read = parse(&node.fields().unwrap()[0]).map(|slice| (slice.id, slice.max));
    assert_eq!(
        read.map_err(|error| error.reason),
        expected.map_err(str::to_owned)
    );
}
