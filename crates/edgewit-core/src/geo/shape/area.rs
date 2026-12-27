//! A part of a query's shape, and how a piece of a document lies to it, with the arithmetic of Lucene's `Polygon2D`,
//! `Line2D`, `Rectangle2D`, `Circle2D` and `Point2D`: on a flat map, of degrees or of any numbers, edges included.

use super::{Surface, pieces::Piece};
use crate::geo::Point;

mod edges;

pub use edges::Edges;

type Spot = [f64; 2];

/// A part of a query's shape.
#[derive(Debug, Clone, PartialEq)]
pub enum Area {
    Point(Spot),
    Line(Edges),
    /// The edge of an area, and its holes.
    Polygon(Edges, Vec<Edges>),
    Box(Bounds),
    Circle {
        centre: Point,
        metres: f64,
    },
    /// A circle on a flat map.
    Disc {
        centre: Spot,
        radius: f64,
    },
}

/// How a piece of a document may have a part of a query in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
    /// The two have nothing in common.
    Apart,
    /// The part is in this piece, or in it and pieces beside it.
    Perhaps,
    /// An edge of the document runs through the part.
    Never,
}

/// West, east, south and north.
type Bounds = [f64; 4];

/// The corners of a piece, and which sides are edges.
#[derive(Debug, Clone)]
pub struct Flat {
    corners: Vec<Spot>,
    edges: Vec<bool>,
}

/// The box around `spots`.
fn around_all(spots: impl IntoIterator<Item = Spot>) -> Bounds {
    let mut out = [f64::MAX, f64::MIN, f64::MAX, f64::MIN];
    for [x, y] in spots {
        let [west, east, south, north] = out;
        out = [west.min(x), east.max(x), south.min(y), north.max(y)];
    }
    out
}

/// Whether two boxes have no place in common.
fn is_apart(a: &Bounds, b: &Bounds) -> bool {
    a[1] < b[0] || a[0] > b[1] || a[3] < b[2] || a[2] > b[3]
}

impl Flat {
    #[must_use]
    pub fn of(piece: &Piece, on: Surface) -> Self {
        let edges = match piece {
            Piece::Point(_) => Vec::new(),
            Piece::Segment(_) => vec![true],
            Piece::Triangle(_, sides) => sides.to_vec(),
        };
        Self {
            corners: piece
                .corners()
                .iter()
                .copied()
                .map(|spot| on.place(spot))
                .collect(),
            edges,
        }
    }

    /// The sides, and whether each is an edge.
    fn sides(&self) -> impl Iterator<Item = (Spot, Spot, bool)> + '_ {
        let next = self.corners.iter().cycle().skip(1);
        let pairs = self.corners.iter().zip(next).zip(&self.edges);
        pairs.map(|((from, to), edge)| (*from, *to, *edge))
    }

    /// Whether `spot` is in the triangle; a point or a segment has nothing in it.
    fn has(&self, spot: Spot) -> bool {
        let [a, b, c] = self.corners.as_slice() else {
            return false;
        };
        let turns = [turn(*a, *b, spot), turn(*b, *c, spot), turn(*c, *a, spot)];
        let is_in_box = (0..2).all(|axis| {
            let all = [a[axis], b[axis], c[axis]];
            all.iter().any(|one| *one <= spot[axis]) && all.iter().any(|one| *one >= spot[axis])
        });
        is_in_box && (turns.iter().all(|turn| *turn >= 0) || turns.iter().all(|turn| *turn <= 0))
    }
}

/// Which way the way from `a` over `b` to `c` turns: 1 left, -1 right, 0 straight on.
fn turn(a: Spot, b: Spot, c: Spot) -> i8 {
    let one = (b[0] - a[0]) * (c[1] - a[1]);
    let other = (c[0] - a[0]) * (b[1] - a[1]);
    i8::from(one > other) - i8::from(one < other)
}

/// Whether two segments meet; with `strictly`, whether each has an end on either side of the other.
///
/// Lucene compares the box of the whole piece where this has the segment's own, and so takes two that lie apart on one
/// line for meeting, or not, depending on how it cut the area.
fn meet((a, b): (Spot, Spot), (c, d): (Spot, Spot), strictly: bool) -> bool {
    let one = turn(c, d, a) * turn(c, d, b);
    let other = turn(a, b, c) * turn(a, b, d);
    if strictly {
        one < 0 && other < 0
    } else {
        one <= 0 && other <= 0 && !is_apart(&around_all([a, b]), &around_all([c, d]))
    }
}

impl Area {
    /// The box around it: west, east, south and north.
    #[must_use]
    pub fn bounds(&self) -> Bounds {
        match self {
            Self::Point([x, y]) => [*x, *x, *y, *y],
            Self::Line(edges) | Self::Polygon(edges, _) => edges.bounds(),
            Self::Box(sides) => *sides,
            Self::Circle { centre, metres } => around(centre, *metres),
            Self::Disc {
                centre: [x, y],
                radius,
            } => [x - radius, x + radius, y - radius, y + radius],
        }
    }

    /// Whether the place is in it.
    #[must_use]
    pub fn contains(&self, spot: Spot) -> bool {
        match self {
            Self::Point(point) => (0..2).all(|axis| point[axis].total_cmp(&spot[axis]).is_eq()),
            Self::Line(edges) => edges.have(spot),
            Self::Polygon(edge, holes) => {
                edge.enclose(spot) && !holes.iter().any(|hole| hole.enclose(spot))
            }
            Self::Box([west, east, south, north]) => {
                (*west..=*east).contains(&spot[0]) && (*south..=*north).contains(&spot[1])
            }
            Self::Circle { centre, metres } => {
                centre.distance(&Point {
                    lat: spot[1],
                    lon: spot[0],
                }) <= *metres
            }
            Self::Disc {
                centre: [x, y],
                radius,
            } => {
                let [along, up] = [x - spot[0], y - spot[1]];
                along * along + up * up <= radius * radius
            }
        }
    }

    /// Whether a side of a piece meets its edge.
    fn meets(&self, side: (Spot, Spot)) -> bool {
        match self {
            Self::Point(point) => {
                !is_apart(&self.bounds(), &around_all([side.0, side.1]))
                    && turn(side.0, side.1, *point) == 0
            }
            Self::Line(edges) | Self::Polygon(edges, _) => edges.are_met(side, false),
            Self::Box(own) => {
                let [west, east, south, north] = *own;
                let corners = [[west, south], [east, south], [east, north], [west, north]];
                super::rings::edges(&corners).any(|edge| meet(side, edge, false))
            }
            Self::Circle { centre, .. } => [-360.0, 0.0, 360.0].iter().any(|turn| {
                nearest(side, [centre.lon + turn, centre.lat])
                    .is_some_and(|spot| self.contains(spot))
            }),
            Self::Disc { centre, .. } => {
                nearest(side, *centre).is_some_and(|spot| self.contains(spot))
            }
        }
    }

    /// Some place in it, which is in the triangle that has all of it.
    fn anchor(&self) -> Spot {
        match self {
            Self::Point(point) => *point,
            Self::Line(edges) | Self::Polygon(edges, _) => edges.first(),
            Self::Box([west, _, south, _]) => [*west, *south],
            Self::Circle { centre, .. } => [centre.lon, centre.lat],
            Self::Disc { centre, .. } => *centre,
        }
    }

    /// Whether the piece has a place in common with it.
    #[must_use]
    pub fn intersects(&self, piece: &Flat) -> bool {
        if let Self::Polygon(_, holes) = self {
            // As Lucene has it: a piece that only touches the edge of a hole from within is in the hole.
            if let [spot] = piece.corners.as_slice() {
                return self.contains(*spot);
            }
            if holes.iter().any(|hole| hole.cover(piece)) {
                return false;
            }
        }
        if let Self::Point(point) = self
            && piece.corners.len() == 3
        {
            return piece.has(*point);
        }
        piece.corners.iter().any(|spot| self.contains(*spot))
            || piece.has(self.anchor())
            || piece.sides().any(|(from, to, _)| self.meets((from, to)))
    }

    /// Whether the piece is all in it. No line is in a line.
    #[must_use]
    pub fn covers(&self, piece: &Flat) -> bool {
        let has_corners = || piece.corners.iter().all(|spot| self.contains(*spot));
        match self {
            Self::Line(_) | Self::Point(_) => piece.corners.len() == 1 && has_corners(),
            Self::Box(_) | Self::Circle { .. } | Self::Disc { .. } => has_corners(),
            Self::Polygon(edge, holes) => {
                has_corners() && edge.cover(piece) && !holes.iter().any(|hole| hole.touch(piece))
            }
        }
    }

    /// Whether the piece has it, or a part of it, in it.
    #[must_use]
    pub fn is_held_by(&self, piece: &Flat) -> Holds {
        if let Self::Point(point) = self {
            let is_held = match piece.corners.as_slice() {
                [spot] => self.contains(*spot),
                [from, to] => self.meets((*from, *to)),
                _ => piece.has(*point),
            };
            return if is_held {
                Holds::Perhaps
            } else {
                Holds::Apart
            };
        }
        // A corner on a line is told by the sides that end there.
        let is_told = matches!(self, Self::Line(_)) && piece.corners.len() > 1;
        if !is_told && piece.corners.iter().any(|spot| self.contains(*spot)) {
            return Holds::Never;
        }
        let mut holds = Holds::Apart;
        for (from, to, is_edge) in piece.sides() {
            if self.meets((from, to)) {
                if is_edge {
                    return Holds::Never;
                }
                holds = Holds::Perhaps;
            }
        }
        if piece.has(self.anchor()) {
            holds = Holds::Perhaps;
        }
        holds
    }
}

/// The place on a segment that is nearest to `spot`, when it is not one of its ends.
fn nearest((a, b): (Spot, Spot), spot: Spot) -> Option<Spot> {
    let [along, up] = [b[0] - a[0], b[1] - a[1]];
    let part = ((spot[0] - a[0]) * along + (spot[1] - a[1]) * up) / (along * along + up * up);
    (0.0..=1.0)
        .contains(&part)
        .then(|| [a[0] + along * part, a[1] + up * part])
}

/// The box around a circle; all longitudes when a pole or the antimeridian is in it.
fn around(centre: &Point, metres: f64) -> Bounds {
    let reach = metres / crate::geo::EARTH_RADIUS;
    let up = reach.to_degrees();
    let (south, north) = (centre.lat - up, centre.lat + up);
    let wide = (reach.sin() / centre.lat.to_radians().cos())
        .asin()
        .to_degrees();
    let (west, east) = (centre.lon - wide, centre.lon + wide);
    let is_whole = south <= -90.0 || north >= 90.0 || !(west >= -180.0 && east <= 180.0);
    let (west, east) = if is_whole {
        (-180.0, 180.0)
    } else {
        (west, east)
    };
    // What rounding may have taken off.
    [west - 1e-6, east + 1e-6, south - 1e-6, north + 1e-6]
}

#[cfg(test)]
mod tests;
