//! Which cells of a grid a shape reaches (ADR 0356): those of the box around it that it has a place in common with, edges
//! included, as OpenSearch's `encodeShape` finds them. It tries one after the other; this halves the box, and leaves a half
//! that the shape does not reach.

use std::{f64::consts::PI, ops::ControlFlow};

use super::{
    Surface,
    area::{Area, Flat},
    pieces::{Piece, around, degrees},
    query::{boxed, boxes},
};
use crate::{
    geo::{
        Point,
        bounds::Bounds,
        cell::{COLUMN, Grid},
        hash,
    },
    stop::Pace,
};

/// The cells of `grid` at one precision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cells {
    /// Geohashes or tiles: there are no hexagons around a shape.
    pub grid: Grid,
    pub precision: u8,
}

/// The first and the last column, and the first and the last row.
type Frame = [[i64; 2]; 2];

impl Cells {
    /// Gives `add` the number of each cell that the shape made of `pieces` reaches, until it breaks; of a shape that has
    /// nothing in `bounds`, none.
    pub fn each(
        self,
        pieces: &[Piece],
        bounds: Option<&Bounds>,
        add: &mut impl FnMut(i64) -> ControlFlow<()>,
    ) {
        let flats: Vec<Flat> = flat(pieces);
        if let Some(frame) = self.frame(pieces)
            && meets(&flats, bounds)
        {
            let flats: Vec<&Flat> = flats.iter().collect();
            // Late or not, the search says so itself.
            let _ = self.walk(frame, &flats, &mut Pace::default(), add);
        }
    }

    /// Whether [`each`](Self::each) gives `cell`.
    #[must_use]
    pub fn reaches(self, cell: i64, pieces: &[Piece], bounds: Option<&Bounds>) -> bool {
        let place = self.place(cell);
        let is_around = self.frame(pieces).is_some_and(|frame| {
            let mut sides = frame.iter().zip(place);
            sides.all(|([first, last], at)| (*first..=*last).contains(&at))
        });
        if !is_around {
            return false;
        }
        let flats = flat(pieces);
        let area = self.area(place.map(|at| [at, at]));
        flats.iter().any(|flat| area.intersects(flat)) && meets(&flats, bounds)
    }

    /// The cells of the box around `pieces`.
    fn frame(self, pieces: &[Piece]) -> Option<Frame> {
        let [west, east, south, north] = around(pieces)?;
        let at = |spot| {
            let [lon, lat] = degrees(spot);
            self.place(self.grid.cell(&Point { lat, lon }, self.precision))
        };
        let ([left, low], [right, high]) = (at([west, south]), at([east, north]));
        Some([[left, right], [low.min(high), low.max(high)]])
    }

    /// The column and the row of `cell`.
    fn place(self, cell: i64) -> [i64; 2] {
        match self.grid {
            Grid::Geohash => hash::place(cell),
            _ => [cell >> COLUMN, cell].map(|bits| bits & ((1 << COLUMN) - 1)),
        }
    }

    fn cell(self, [column, row]: [i64; 2]) -> i64 {
        match self.grid {
            Grid::Geohash => hash::placed([column, row], self.precision),
            _ => i64::from(self.precision) << (2 * COLUMN) | column << COLUMN | row,
        }
    }

    /// The box around the cells of `frame`.
    fn area(self, [[left, right], [top, bottom]]: Frame) -> Area {
        let part = |at: i64, bits: u32| steps(at) / 2.0_f64.powi(bits.cast_signed());
        let (columns, rows) = match self.grid {
            Grid::Geohash => hash::bits(self.precision.into()),
            _ => (self.precision.into(), self.precision.into()),
        };
        let lon = |at| part(at, columns) * 360.0 - 180.0;
        let (south, north) = if self.grid == Grid::Geohash {
            let lat = |at| part(at, rows) * 180.0 - 90.0;
            (lat(top), lat(bottom + 1))
        } else {
            let lat = |at| (PI - 2.0 * PI * part(at, rows)).sinh().atan().to_degrees();
            (lat(bottom + 1), lat(top))
        };
        boxed(lon(left), lon(right + 1), south, north)
    }

    fn walk(
        self,
        frame: Frame,
        pieces: &[&Flat],
        pace: &mut Pace,
        add: &mut impl FnMut(i64) -> ControlFlow<()>,
    ) -> ControlFlow<()> {
        let area = self.area(frame);
        let inside = pieces
            .iter()
            .copied()
            .filter(|piece| area.intersects(piece));
        let inside: Vec<&Flat> = inside.collect();
        if inside.is_empty() {
            return ControlFlow::Continue(());
        }
        if pace.late() {
            return ControlFlow::Break(());
        }
        let longer = usize::from(length(frame[1]) > length(frame[0]));
        let [first, last] = frame[longer];
        if first == last {
            return add(self.cell(frame.map(|[at, _]| at)));
        }
        let middle = first + (last - first) / 2;
        for half in [[first, middle], [middle + 1, last]] {
            let mut frame = frame;
            frame[longer] = half;
            self.walk(frame, &inside, pace, add)?;
        }
        ControlFlow::Continue(())
    }
}

/// A column or a row as a number; there are fewer than 2^31.
fn steps(at: i64) -> f64 {
    i32::try_from(at).map_or(f64::MAX, f64::from)
}

fn length([first, last]: [i64; 2]) -> i64 {
    last - first
}

fn flat(pieces: &[Piece]) -> Vec<Flat> {
    let flats = pieces.iter().map(|piece| Flat::of(piece, Surface::Globe));
    flats.collect()
}

/// Whether one of `flats` has a place in `bounds`, when there are any.
fn meets(flats: &[Flat], bounds: Option<&Bounds>) -> bool {
    bounds.is_none_or(|bounds| {
        let areas = boxes(bounds);
        let mut all = flats.iter();
        all.any(|flat| areas.iter().any(|area| area.intersects(flat)))
    })
}

#[cfg(test)]
mod tests;
