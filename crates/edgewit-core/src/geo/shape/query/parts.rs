//! A query's shape in parts.

use super::{Area, Geometry, IndexError, Path, Point, degrees, in_range, rings};
use crate::geo::{
    bounds::Bounds,
    shape::{area::Edges, pieces},
};

/// The parts of `shape`. One that crosses the antimeridian is there once for each side of it.
///
/// # Errors
///
/// OpenSearch's for places out of range, and edges that touch themselves.
pub fn parts(shape: &Geometry) -> Result<Vec<Area>, IndexError> {
    let mut out = Vec::new();
    add(shape, &mut out)?;
    Ok(out)
}

fn add(shape: &Geometry, out: &mut Vec<Area>) -> Result<(), IndexError> {
    match shape {
        Geometry::Point(place) => {
            in_range(place.x, place.y)?;
            out.push(Area::Point(degrees(pieces::spot([place.x, place.y]))));
        }
        Geometry::MultiPoint(places) => {
            for place in places {
                add(&Geometry::Point(*place), out)?;
            }
        }
        Geometry::Line(path) => line(path, out)?,
        Geometry::MultiLine(paths) => paths.iter().try_for_each(|path| line(path, out))?,
        Geometry::Polygon(edges) => polygon(edges, out)?,
        Geometry::MultiPolygon(polygons) => {
            for edges in polygons {
                polygon(edges, out)?;
            }
        }
        Geometry::Envelope {
            west,
            east,
            north,
            south,
        } => {
            in_range(*west, *north)?;
            in_range(*east, *south)?;
            if west > east {
                out.push(boxed(*west, 180.0, *south, *north));
                out.push(boxed(-180.0, *east, *south, *north));
            } else {
                out.push(boxed(*west, *east, *south, *north));
            }
        }
        Geometry::Circle { centre, metres } => {
            in_range(centre.x, centre.y)?;
            out.push(Area::Circle {
                centre: Point {
                    lat: centre.y,
                    lon: centre.x,
                },
                metres: *metres,
            });
        }
        Geometry::Collection(shapes) => {
            for shape in shapes {
                add(shape, out)?;
            }
        }
    }
    Ok(())
}

/// A box in the steps of the index: its west and south rounded up, its east and north down, as Lucene does.
#[must_use]
pub fn boxed(west: f64, east: f64, south: f64, north: f64) -> Area {
    let [left, low] = degrees(pieces::spot_up([west, south]));
    let [right, high] = degrees(pieces::spot([east, north]));
    Area::Box([left, right, low, high])
}

/// The one or two boxes that `bounds` are.
#[must_use]
pub fn boxes(bounds: &Bounds) -> Vec<Area> {
    let Bounds {
        top,
        left,
        bottom,
        right,
    } = *bounds;
    if left > right {
        vec![
            boxed(left, 180.0, bottom, top),
            boxed(-180.0, right, bottom, top),
        ]
    } else {
        vec![boxed(left, right, bottom, top)]
    }
}

fn line(path: &Path, out: &mut Vec<Area>) -> Result<(), IndexError> {
    rings::few_turns(path)?;
    let spots: Vec<[f64; 2]> = path
        .iter()
        .map(|place| [place.x, rings::latitude(place.y)])
        .collect();
    for turn in turns(&spots) {
        let spots = moved(&spots, turn);
        let segments = spots.windows(2).map(|ends| (ends[0], ends[1]));
        out.push(Area::Line(Edges::of(segments.collect())));
    }
    Ok(())
}

fn polygon(edges: &[Path], out: &mut Vec<Area>) -> Result<(), IndexError> {
    let laid = rings::laid_out(edges, true)?;
    let Some(shell) = laid.first() else {
        return Ok(());
    };
    for turn in turns(shell) {
        let mut all = laid.iter().map(|ring| ring_of(&moved(ring, turn)));
        if let Some(shell) = all.next() {
            out.push(Area::Polygon(shell, all.collect()));
        }
    }
    Ok(())
}

/// A ring whose last place goes back to the first.
#[must_use]
pub fn ring_of(spots: &[[f64; 2]]) -> Edges {
    Edges::of(rings::edges(spots).collect())
}

/// How far to move the places, in degrees, for each time that they go around: 0 when they are all in range.
fn turns(spots: &[[f64; 2]]) -> Vec<f64> {
    let (west, east) = spots
        .iter()
        .fold((f64::MAX, f64::MIN), |(west, east), spot| {
            (west.min(spot[0]), east.max(spot[0]))
        });
    let mut out = Vec::new();
    let mut turn = ((west + 180.0) / 360.0).floor();
    loop {
        out.push(-360.0 * turn);
        if east <= turn * 360.0 + 180.0 {
            return out;
        }
        turn += 1.0;
    }
}

fn moved(spots: &[[f64; 2]], by: f64) -> Vec<[f64; 2]> {
    spots.iter().map(|[x, y]| [x + by, *y]).collect()
}
