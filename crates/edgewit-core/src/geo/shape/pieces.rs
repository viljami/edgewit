//! What the index holds of a shape (ADR 0199): its points, the segments of its lines, and the triangles its areas are cut
//! into, as Lucene's `LatLonShape` has them. A coordinate is one of 2^32 steps.

use super::{Geometry, Path, Reading, Surface, in_range, rings};
use crate::error::IndexError;

mod code;
mod crossing;
mod plane;
mod triangles;

pub use code::decode;

/// A longitude and a latitude in steps.
pub type Spot = [i32; 2];

/// The degrees of a step of longitude and of latitude.
const STEP: [f64; 2] = [360.0 / 4_294_967_296.0, 180.0 / 4_294_967_296.0];
/// The most corners of an area. A comb of so many takes seconds to cut, and one of twice as many four times as long.
const CORNERS: u64 = 100_000;
/// The steps around the Earth.
const AROUND: i64 = 1 << 32;

/// A part of a shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Piece {
    Point(Spot),
    Segment([Spot; 2]),
    /// A triangle, and which of its sides, from each corner to the next, are edges of the shape.
    Triangle([Spot; 3], [bool; 3]),
}

impl Piece {
    #[must_use]
    pub fn corners(&self) -> &[Spot] {
        match self {
            Self::Point(spot) => std::slice::from_ref(spot),
            Self::Segment(ends) => ends,
            Self::Triangle(corners, _) => corners,
        }
    }

    /// A segment, or the point that both its ends are.
    fn segment(from: Spot, to: Spot) -> Self {
        if from == to {
            Self::Point(from)
        } else {
            Self::Segment([from, to])
        }
    }
}

/// A coordinate in degrees, as Lucene reads it back.
#[must_use]
pub fn degrees(spot: Spot) -> [f64; 2] {
    [f64::from(spot[0]) * STEP[0], f64::from(spot[1]) * STEP[1]]
}

/// The box around `pieces`: west, east, south and north.
#[must_use]
pub fn around(pieces: &[Piece]) -> Option<[i32; 4]> {
    let steps = |axis: usize| {
        let spots = pieces.iter().flat_map(Piece::corners);
        spots.map(move |spot| spot[axis])
    };
    Some([
        steps(0).min()?,
        steps(0).max()?,
        steps(1).min()?,
        steps(1).max()?,
    ])
}

/// A shape as a shard indexes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Indexable {
    /// The pieces, as [`decode`] reads them.
    pub code: String,
    /// The box around them: west, east, south and north.
    pub bounds: [i32; 4],
}

impl Indexable {
    /// Cuts `shape`, read as `how` says.
    ///
    /// # Errors
    ///
    /// Those of [`of`](Self::of) and [`on_plane`](Self::on_plane).
    pub fn on(shape: &Geometry, how: Reading) -> Result<Self, IndexError> {
        match how.on {
            Surface::Globe => Self::of(shape, how.right),
            Surface::Plane => Self::on_plane(shape),
        }
    }

    /// Cuts `shape`; `right` is whether the outer edges of its areas go counterclockwise.
    ///
    /// # Errors
    ///
    /// OpenSearch's cause for a shape it cannot index, and an area with too many corners.
    pub fn of(shape: &Geometry, right: bool) -> Result<Self, IndexError> {
        check_work(shape)?;
        let mut pieces = Vec::new();
        cut(shape, right, &mut pieces)?;
        Ok(Self::with(&pieces))
    }

    fn with(pieces: &[Piece]) -> Self {
        Self {
            code: code::encode(pieces),
            bounds: around(pieces).unwrap_or([i32::MAX, i32::MIN, i32::MAX, i32::MIN]),
        }
    }
}

/// Refuses a shape that would take too long to cut.
fn check_work(shape: &Geometry) -> Result<(), IndexError> {
    if work(shape) <= CORNERS * CORNERS {
        return Ok(());
    }
    Err(IndexError::illegal_argument(format!(
        "The areas of a shape can have {CORNERS} corners, or more when they are many small ones"
    )))
}

/// How long it takes at worst to cut the areas of `shape`: that grows with the square of an area's corners.
fn work(shape: &Geometry) -> u64 {
    let of = |edges: &[Path]| {
        let corners = edges.iter().map(Vec::len).sum::<usize>();
        u64::try_from(corners).map_or(u64::MAX, |corners| corners.saturating_mul(corners))
    };
    let sum = |works: &mut dyn Iterator<Item = u64>| works.fold(0, u64::saturating_add);
    match shape {
        Geometry::Polygon(edges) => of(edges),
        Geometry::MultiPolygon(polygons) => sum(&mut polygons.iter().map(|edges| of(edges))),
        Geometry::Collection(shapes) => sum(&mut shapes.iter().map(work)),
        _ => 0,
    }
}

fn cut(shape: &Geometry, right: bool, out: &mut Vec<Piece>) -> Result<(), IndexError> {
    match shape {
        Geometry::Point(place) => {
            // Only what is no number: other places are brought into range.
            let or_nan = |number: f64| if number.is_nan() { number } else { 0.0 };
            in_range(or_nan(place.x), or_nan(place.y))?;
            let point = super::super::Point {
                lat: place.y,
                lon: place.x,
            };
            let point = point.wrapped();
            out.push(Piece::Point(spot([point.lon, point.lat])));
            Ok(())
        }
        Geometry::MultiPoint(places) => places
            .iter()
            .try_for_each(|place| cut(&Geometry::Point(*place), right, out)),
        Geometry::Line(path) => line(path, out),
        Geometry::MultiLine(paths) => paths.iter().try_for_each(|path| line(path, out)),
        Geometry::Polygon(edges) => triangles::area(&rings::laid_out(edges, right)?, out),
        Geometry::MultiPolygon(polygons) => polygons
            .iter()
            .try_for_each(|edges| triangles::area(&rings::laid_out(edges, right)?, out)),
        Geometry::Envelope {
            west,
            east,
            north,
            south,
        } => {
            in_range(*west, *north)?;
            in_range(*east, *south)?;
            let around = if west > east { 360.0 } else { 0.0 };
            let east = east + around;
            if steps(*west, 0) == steps(east, 0) || steps(*north, 1) == steps(*south, 1) {
                return Err(IndexError::illegal_argument(
                    "at least three non-collinear points required",
                ));
            }
            let corners = [
                [*west, *south],
                [east, *south],
                [east, *north],
                [*west, *north],
            ];
            triangles::area(&[corners.to_vec()], out)
        }
        Geometry::Circle { .. } => Err(IndexError::of_kind(
            crate::error::ErrorKind::UnsupportedOperationException,
            "circle geometry is not supported",
        )),
        Geometry::Collection(shapes) => shapes.iter().try_for_each(|shape| cut(shape, right, out)),
    }
}

/// A coordinate rounded down to a step; `axis` is 0 for a longitude, which may be past 180, and 1 for a latitude.
fn steps(degrees: f64, axis: usize) -> i64 {
    num_traits::cast((degrees / STEP[axis]).floor()).unwrap_or_default()
}

/// A step within the Earth's: the last one for 90 degrees north or 180 east.
fn within(step: i64) -> i32 {
    let step = step.clamp(i32::MIN.into(), i32::MAX.into());
    i32::try_from(step).unwrap_or_default()
}

/// A place in range, in steps.
#[must_use]
pub fn spot(place: [f64; 2]) -> Spot {
    [within(steps(place[0], 0)), within(steps(place[1], 1))]
}

/// [`spot`], rounded up.
#[must_use]
pub fn spot_up(place: [f64; 2]) -> Spot {
    [0, 1].map(|axis| {
        let step = (place[axis] / STEP[axis]).ceil();
        within(num_traits::cast(step).unwrap_or_default())
    })
}

/// The segments of a line, cut where they cross the antimeridian.
fn line(path: &Path, out: &mut Vec<Piece>) -> Result<(), IndexError> {
    rings::few_turns(path)?;
    let spots: Vec<[i64; 2]> = path
        .iter()
        .map(|place| [steps(place.x, 0), steps(rings::latitude(place.y), 1)])
        .collect();
    for ends in spots.windows(2) {
        let mut rest = Vec::new();
        by_turn(&[(ends[0], true), (ends[1], false)], &mut rest);
        for part in rest {
            if let [(from, _), (to, _)] = part.as_slice() {
                out.push(Piece::segment(*from, *to));
            }
        }
    }
    Ok(())
}

/// A corner, and whether the side from it to the next is an edge of the shape.
type Corner<T> = ([T; 2], bool);

/// Cuts a segment or a convex area at every antimeridian it crosses, and brings each part into range.
fn by_turn(corners: &[Corner<i64>], out: &mut Vec<Vec<Corner<i32>>>) {
    let half = AROUND / 2;
    let xs = corners.iter().map(|([x, _], _)| *x);
    let (Some(west), Some(east)) = (xs.clone().min(), xs.max()) else {
        return;
    };
    let mut turn = (west + half).div_euclid(AROUND);
    let mut rest = corners.to_vec();
    loop {
        let border = turn * AROUND + half;
        let part = if east > border {
            let part = side(&rest, |x| border - x);
            rest = side(&rest, |x| x - border);
            part
        } else {
            std::mem::take(&mut rest)
        };
        let shifted = part
            .iter()
            .map(|([x, y], edge)| ([within(x - turn * AROUND), within(*y)], *edge));
        out.push(shifted.collect());
        if rest.is_empty() {
            return;
        }
        turn += 1;
    }
}

/// The part of a segment or a convex area where `inside` of the longitude is not negative. Its new side is an edge, as in
/// Lucene, where no shape contains one that crosses the antimeridian.
fn side(corners: &[Corner<i64>], inside: impl Fn(i64) -> i64) -> Vec<Corner<i64>> {
    let mut out = Vec::new();
    let is_segment = corners.len() == 2;
    let mut sides: Vec<_> = rings::edges(corners).collect();
    if is_segment {
        sides.truncate(1);
    }
    for ((from, edge), (to, _)) in sides {
        let (at, then) = (inside(from[0]), inside(to[0]));
        if at >= 0 {
            // A side that leaves here goes on along the border.
            out.push((from, edge || (at == 0 && then < 0)));
        }
        if (at > 0 && then < 0) || (at < 0 && then > 0) {
            let cut = [
                from[0] + (to[0] - from[0]).signum() * at.abs(),
                between(from[1], to[1], at.abs(), (to[0] - from[0]).abs()),
            ];
            out.push((cut, edge || then < 0));
        }
        if is_segment && then >= 0 {
            out.push((to, false));
        }
    }
    out
}

/// The latitude `part` of `whole` steps on the way.
fn between(from: i64, to: i64, part: i64, whole: i64) -> i64 {
    let way = i128::from(to - from) * i128::from(part);
    from + i64::try_from(way.div_euclid(i128::from(whole))).unwrap_or_default()
}

#[cfg(test)]
mod tests;
