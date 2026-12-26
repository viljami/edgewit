//! Shapes on a flat map, cut into pieces.

use std::collections::HashMap;

use num_traits::AsPrimitive;

use super::{Indexable, Piece, triangles};
use crate::{
    error::{ErrorKind, IndexError},
    geo::shape::{
        Geometry, Path, plane,
        rings::{self, Spot},
    },
    search::describe::java_float,
};

/// How many characters of a hole an error shows.
const SHOWN: usize = 100;
/// The areas are cut on a grid of so many steps, as a power of two, from one side to the other.
const STEPS: f64 = 32.0;

impl Indexable {
    /// Cuts `shape` on a flat map.
    ///
    /// # Errors
    ///
    /// OpenSearch's cause for a shape it cannot index, and an area with too many corners.
    pub fn on_plane(shape: &Geometry) -> Result<Self, IndexError> {
        super::check_work(shape)?;
        let mut pieces = Vec::new();
        cut(shape, &mut pieces)?;
        Ok(Self::with(&pieces))
    }
}

fn cut(shape: &Geometry, out: &mut Vec<Piece>) -> Result<(), IndexError> {
    match shape {
        Geometry::Point(place) => {
            let place = plane::rounded([place.x, place.y])?;
            out.push(Piece::Point(plane::spot(place)));
            Ok(())
        }
        Geometry::MultiPoint(places) => places
            .iter()
            .try_for_each(|place| cut(&Geometry::Point(*place), out)),
        Geometry::Line(path) => line(path, out),
        Geometry::MultiLine(paths) => paths.iter().try_for_each(|path| line(path, out)),
        Geometry::Polygon(edges) => polygon(edges, out),
        Geometry::MultiPolygon(polygons) => {
            polygons.iter().try_for_each(|edges| polygon(edges, out))
        }
        Geometry::Envelope {
            west,
            east,
            north,
            south,
        } => {
            let corners = [
                [*west, *south],
                [*east, *south],
                [*east, *north],
                [*west, *north],
            ];
            let corners = corners.into_iter().map(plane::rounded);
            area(&[corners.collect::<Result<_, _>>()?], out)
        }
        Geometry::Circle { .. } => Err(IndexError::of_kind(
            ErrorKind::UnsupportedOperationException,
            "CIRCLE is not supported",
        )),
        Geometry::Collection(shapes) => shapes.iter().try_for_each(|shape| cut(shape, out)),
    }
}

/// The places of `path` as an index has them.
fn rounded(path: &Path) -> Result<Vec<[f32; 2]>, IndexError> {
    let places = path.iter();
    places
        .map(|place| plane::rounded([place.x, place.y]))
        .collect()
}

fn line(path: &Path, out: &mut Vec<Piece>) -> Result<(), IndexError> {
    let spots: Vec<_> = rounded(path)?.into_iter().map(plane::spot).collect();
    out.extend(
        spots
            .windows(2)
            .map(|ends| Piece::segment(ends[0], ends[1])),
    );
    Ok(())
}

fn polygon(edges: &[Path], out: &mut Vec<Piece>) -> Result<(), IndexError> {
    let rings = edges.iter().map(rounded);
    area(&rings.collect::<Result<Vec<_>, _>>()?, out)
}

/// Adds the triangles of the area between the first of `rings` and the others, its holes.
fn area(rings: &[Vec<[f32; 2]>], out: &mut Vec<Piece>) -> Result<(), IndexError> {
    let Some((shell, holes)) = rings.split_first() else {
        return Ok(());
    };
    let grid = Grid::around(shell);
    let mut given = HashMap::new();
    let mut stepped = |ring: &Vec<[f32; 2]>| {
        let places: Vec<Spot> = ring.iter().map(|place| place.map(f64::from)).collect();
        for (place, rounded) in places.iter().zip(ring) {
            given.entry(grid.step(*place)).or_insert(*rounded);
        }
        triangles::without_repeats(triangles::bent(&places).into_iter().map(|at| grid.step(at)))
    };
    let mut rings = vec![stepped(shell)];
    if triangles::twice_area(&rings[0]) == 0 && triangles::is_straight(&rings[0]) {
        return Err(IndexError::illegal_argument(
            "at least three non-collinear points required",
        ));
    }
    for hole in holes {
        let spots = stepped(hole);
        if triangles::twice_area(&spots) == 0 {
            continue;
        }
        if !is_beside(&rings[0], &spots) {
            return Err(no_hole(hole));
        }
        rings.push(spots);
    }
    for (corners, sides) in triangles::of(&rings)? {
        // Every corner is one of the given places.
        let corners = corners.map(|at| given.get(&at).copied().unwrap_or_default());
        out.push(Piece::Triangle(corners.map(plane::spot), sides));
    }
    Ok(())
}

/// Whether an edge of the area is west of the hole, at the height of its westernmost place.
fn is_beside(shell: &[[i64; 2]], hole: &[[i64; 2]]) -> bool {
    let Some([x, y]) = hole.iter().min() else {
        return true;
    };
    rings::edges(shell).any(|(from, to)| {
        from[0].min(to[0]) <= *x && (from[1].min(to[1])..=from[1].max(to[1])).contains(y)
    })
}

fn no_hole(ring: &[[f32; 2]]) -> IndexError {
    let places = ring
        .iter()
        .map(|[x, y]| format!("[{}, {}]", java_float(*x), java_float(*y)));
    let mut shown = format!("[{}]", places.collect::<Vec<_>>().join(", "));
    if shown.len() > SHOWN {
        shown.truncate(SHOWN);
        shown.push_str("...");
    }
    IndexError::illegal_argument(format!("Illegal hole detected: {shown}"))
}

/// A grid over an area, on whose whole numbers it is cut. A step is a power of two, so that short coordinates stay exact.
struct Grid {
    corner: Spot,
    per_step: f64,
}

impl Grid {
    fn around(ring: &[[f32; 2]]) -> Self {
        let sides = [0, 1].map(|axis| {
            let along = ring.iter().map(|place| f64::from(place[axis]));
            along.fold((f64::MAX, f64::MIN), |(low, high), at| {
                (low.min(at), high.max(at))
            })
        });
        let extent = sides
            .iter()
            .fold(0.0, |most: f64, (low, high)| most.max(high - low));
        let per_step = if extent > 0.0 {
            (STEPS - extent.log2().ceil()).exp2()
        } else {
            1.0
        };
        Self {
            corner: sides.map(|(low, _)| low),
            per_step,
        }
    }

    fn step(&self, place: Spot) -> [i64; 2] {
        [0, 1].map(|axis| {
            ((place[axis] - self.corner[axis]) * self.per_step)
                .round()
                .as_()
        })
    }
}

#[cfg(test)]
mod tests;
