use rstest::rstest;

use super::*;

const HELSINKI: Point = Point {
    lat: 60.17,
    lon: 24.94,
};

/// The names OpenSearch gives.
#[rstest]
#[case(Grid::Geohash, 5, "ud9wr")]
#[case(Grid::Geohash, 12, "ud9wr98g8hgy")]
#[case(Grid::Tile, 0, "0/0/0")]
#[case(Grid::Tile, 7, "7/72/37")]
#[case(Grid::Tile, 29, "29/305628679/155398767")]
fn a_place_is_in_a_cell(#[case] grid: Grid, #[case] precision: u8, #[case] name: &str) {
    let cell = grid.cell(&HELSINKI.stored(), precision);
    assert_eq!(grid.name(cell), name);
    assert_eq!(grid.named(name), Some((precision, cell)));
}

#[rstest]
#[case(90.0, -180.0, "3/0/0")]
#[case(-90.0, 180.0, "3/7/7")]
#[case(0.0, 0.0, "3/4/4")]
fn the_edge_of_the_map_is_in_its_last_tile(#[case] lat: f64, #[case] lon: f64, #[case] name: &str) {
    let cell = Grid::Tile.cell(&Point { lat, lon }, 3);
    assert_eq!(Grid::Tile.name(cell), name);
}

#[rstest]
#[case(Grid::Geohash, "ua")]
#[case(Grid::Geohash, "")]
#[case(Grid::Tile, "3/4")]
#[case(Grid::Tile, "30/0/0")]
#[case(Grid::Tile, "3/x/0")]
#[case(Grid::Hexagon, "")]
#[case(Grid::Hexagon, "85")]
#[case(Grid::Hexagon, "851126d3ffffffx")]
fn a_name_of_no_cell(#[case] grid: Grid, #[case] name: &str) {
    assert_eq!(grid.named(name), None);
}

/// The number of a tile holds its zoom, column and row, on the map or not.
#[rstest]
#[case("7/72/37", Some((7 << 58) + (72 << 29) + 37))]
#[case("3/99/99", Some((3 << 58) + (99 << 29) + 99))]
#[case("0/0/0", Some(0))]
#[case("7/72", None)]
#[case("7/72/37/1", None)]
#[case("7/72/x", None)]
#[case("7/72/3000000000", None)]
fn the_number_of_a_tile(#[case] name: &str, #[case] number: Option<i64>) {
    assert_eq!(Grid::tile(name), number);
}
