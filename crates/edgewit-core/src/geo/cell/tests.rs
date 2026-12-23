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
fn a_name_of_no_cell(#[case] grid: Grid, #[case] name: &str) {
    assert_eq!(grid.named(name), None);
}
