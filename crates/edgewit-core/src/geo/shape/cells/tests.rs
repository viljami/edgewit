use rstest::rstest;
use serde_json::json;

use super::*;
use crate::geo::shape::{
    Reading,
    pieces::{Indexable, decode},
    read,
};

fn pieces(shape: &str) -> Vec<Piece> {
    let how = Reading {
        on: Surface::Globe,
        right: true,
        coerce: false,
        ignore_z: true,
    };
    let shape = read(&json!(shape), how).expect("a shape");
    decode(&Indexable::on(&shape, how).expect("pieces").code)
}

fn named(cells: Cells, shape: &str, bounds: Option<&Bounds>) -> Vec<String> {
    let mut found = Vec::new();
    cells.each(&pieces(shape), bounds, &mut |cell| {
        found.push(cells.grid.name(cell));
        ControlFlow::Continue(())
    });
    found.sort();
    found
}

const HOLE: &str = "POLYGON ((0 0, 40 0, 40 40, 0 40, 0 0), (2 2, 2 38, 38 38, 38 2, 2 2))";
const ACROSS: &str = "POLYGON ((170 -10, 190 -10, 190 10, 170 10, 170 -10))";
const LINE: &str = "LINESTRING (24.9 60.1, 25.4 60.4)";

/// OpenSearch 3.10.1's buckets.
#[rstest]
#[case::point(Grid::Tile, 29, "POINT (24.94 60.17)", &["29/305628679/155398767"])]
#[case::letters(Grid::Geohash, 12, "POINT (24.94 60.17)", &["ud9wr98g8hgy"])]
#[case::hole(Grid::Tile, 3, HOLE, &["3/4/3", "3/4/4"])]
#[case::hole_letters(Grid::Geohash, 2, HOLE, &["s0", "s1", "s2", "s4", "s5", "s8", "sb", "sc", "sf", "sg", "sh", "sj", "sn", "sp", "sq", "sr", "su", "sv", "sw", "sx", "sy", "sz"])]
#[case::across(Grid::Tile, 3, ACROSS, &["3/0/3", "3/0/4", "3/7/3", "3/7/4"])]
#[case::across_letters(Grid::Geohash, 2, ACROSS, &["2n", "2p", "80", "81", "ry", "rz", "xb", "xc"])]
#[case::pole(Grid::Tile, 3, "POINT (10 90)", &[])]
#[case::pole_letters(Grid::Geohash, 2, "POINT (10 90)", &["up"])]
#[case::whole_world(Grid::Tile, 0, LINE, &["0/0/0"])]
fn a_shape_is_in_the_cells_it_reaches(
    #[case] grid: Grid,
    #[case] precision: u8,
    #[case] shape: &str,
    #[case] expected: &[&str],
) {
    assert_eq!(named(Cells { grid, precision }, shape, None), expected);
}

/// The box has no say in which cells.
#[rstest]
#[case::inside(60.0, 24.0, &["ud9", "udc", "udd", "udf"])]
#[case::beside(60.0, 26.5, &[])]
fn a_shape_outside_the_box_has_no_cells(
    #[case] bottom: f64,
    #[case] left: f64,
    #[case] expected: &[&str],
) {
    let bounds = Bounds {
        top: 61.0,
        left,
        bottom,
        right: 27.0,
    };
    let cells = Cells {
        grid: Grid::Geohash,
        precision: 3,
    };
    let area = "POLYGON ((24 60, 26 60, 26 61, 24 61, 24 60))";
    assert_eq!(named(cells, area, Some(&bounds)), expected);
    let cell = cells.grid.named("ud9").expect("a cell").1;
    let reaches = cells.reaches(cell, &pieces(area), Some(&bounds));
    assert_eq!(reaches, !expected.is_empty());
}

/// Halving finds what trying every cell of the box does, and [`Cells::reaches`] agrees.
#[rstest]
#[case::tiles(Grid::Tile, 6)]
#[case::letters(Grid::Geohash, 3)]
#[case::two_letters(Grid::Geohash, 2)]
fn no_cell_is_left_out(
    #[case] grid: Grid,
    #[case] precision: u8,
    #[values(HOLE, ACROSS, LINE, "LINESTRING (-180 -90, 179 85)", "POINT (0 0)")] shape: &str,
) {
    let cells = Cells { grid, precision };
    let pieces = pieces(shape);
    let [columns, rows] = cells.frame(&pieces).expect("a box");
    let all = (columns[0]..=columns[1])
        .flat_map(|column| (rows[0]..=rows[1]).map(move |row| [column, row]));
    let one = |place: &[i64; 2]| cells.reaches(cells.cell(*place), &pieces, None);
    let mut expected: Vec<i64> = all.filter(one).map(|place| cells.cell(place)).collect();
    expected.sort_unstable();
    let mut found = Vec::new();
    cells.each(&pieces, None, &mut |cell| {
        found.push(cell);
        ControlFlow::Continue(())
    });
    found.sort_unstable();
    assert_eq!(found, expected);
    assert!(
        expected
            .iter()
            .all(|cell| cells.cell(cells.place(*cell)) == *cell)
    );
}

#[test]
fn a_full_reader_ends_the_search_for_cells() {
    let cells = Cells {
        grid: Grid::Tile,
        precision: 29,
    };
    let mut count = 0;
    cells.each(&pieces(HOLE), None, &mut |_| {
        count += 1;
        if count == 10 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
    assert_eq!(count, 10);
}

/// A box without a width is one line, not the way around the world.
#[test]
fn a_box_of_no_width_is_a_line() {
    let at = |left, right| Bounds {
        top: 61.0,
        left,
        bottom: 60.0,
        right,
    };
    let count = |left, right| boxes(&at(left, right)).len();
    assert_eq!(
        (count(24.0, 24.0), count(24.0, 25.0), count(25.0, 24.0)),
        (1, 1, 2)
    );
}
