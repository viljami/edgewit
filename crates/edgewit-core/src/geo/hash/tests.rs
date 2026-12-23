use rstest::rstest;

use super::{Point, corner, length_for, neighbours, of};

#[rstest]
#[case::jutland(57.64911, 10.40744, 11, "u4pruydqqvj")]
#[case::short(57.64911, 10.40744, 1, "u")]
#[case::none(57.64911, 10.40744, 0, "")]
#[case::spain(42.6, -5.6, 5, "ezs42")]
#[case::south_west(-90.0, -180.0, 12, "000000000000")]
#[case::north_east(90.0, 180.0, 12, "zzzzzzzzzzzz")]
#[case::out_of_range(97.0, -200.0, 3, "bpb")]
#[case::longer_than_there_are(90.0, 180.0, 13, "zzzzzzzzzzzz")]
fn a_point_is_in_a_cell(
    #[case] lat: f64,
    #[case] lon: f64,
    #[case] length: usize,
    #[case] hash: &str,
) {
    assert_eq!(of(Point { lat, lon }, length), hash);
}

#[rstest]
#[case::south_west("u10", 50.625, 0.0)]
#[case::one_letter("1", -90.0, -135.0)]
#[case::more_than_there_are("s00000000000zzz", 0.0, 0.0)]
fn the_corner_of_a_cell(#[case] hash: &str, #[case] lat: f64, #[case] lon: f64) {
    assert_eq!(corner(hash), Ok(Point { lat, lon }));
}

#[rstest]
#[case::inside("dqcjq", &["dqcjj", "dqcjm", "dqcjn", "dqcjp", "dqcjr", "dqcjw", "dqcjx", "dqcjt"])]
#[case::one_letter("u", &["e", "g", "s", "t", "v"])]
#[case::across_the_date_line("8", &["2", "3", "9", "b", "c", "r", "x", "z"])]
#[case::no_geohash("a", &[])]
fn the_cells_around_a_cell(#[case] hash: &str, #[case] expected: &[&str]) {
    let mut found = neighbours(hash);
    found.sort_unstable();
    let mut expected = expected.to_vec();
    expected.sort_unstable();

    assert_eq!(found, expected);
}

/// As OpenSearch 3.10.1 has them for the `precision` of a context that a search asks for.
#[rstest]
#[case(0.0, 24)]
#[case(0.05, 13)]
#[case(0.1, 12)]
#[case(1.0, 11)]
#[case(4.0, 10)]
#[case(20.0, 9)]
#[case(100.0, 8)]
#[case(1500.0, 7)]
#[case(5_000.0, 6)]
#[case(20_000.0, 5)]
#[case(100_000.0, 4)]
#[case(600_000.0, 3)]
#[case(5_000_000.0, 2)]
#[case(40_000_000.0, 1)]
#[case(100_000_000.0, 1)]
fn letters_for_a_distance(#[case] metres: f64, #[case] letters: usize) {
    assert_eq!(length_for(metres), letters);
}
