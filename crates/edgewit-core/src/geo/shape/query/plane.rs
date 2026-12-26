//! The parts of a query's shape on a flat map.

use super::{Area, Geometry, IndexError, Path, ring_of};
use crate::{
    geo::shape::{area::Edges, plane},
    search::describe::java_float,
};

/// The parts of `shape`.
///
/// # Errors
///
/// OpenSearch's for a coordinate that no `float` holds, a box with its sides swapped, and a circle without a size.
pub fn plane_parts(shape: &Geometry) -> Result<Vec<Area>, IndexError> {
    let mut out = Vec::new();
    add(shape, &mut out)?;
    Ok(out)
}

fn add(shape: &Geometry, out: &mut Vec<Area>) -> Result<(), IndexError> {
    match shape {
        Geometry::Point(place) => out.push(Area::Point(spot([place.x, place.y])?)),
        Geometry::MultiPoint(places) => {
            for place in places {
                out.push(Area::Point(spot([place.x, place.y])?));
            }
        }
        Geometry::Line(path) => out.push(line(path)?),
        Geometry::MultiLine(paths) => {
            for path in paths {
                out.push(line(path)?);
            }
        }
        Geometry::Polygon(edges) => out.extend(polygon(edges)?),
        Geometry::MultiPolygon(polygons) => {
            for edges in polygons {
                out.extend(polygon(edges)?);
            }
        }
        Geometry::Envelope {
            west,
            east,
            north,
            south,
        } => {
            for (low, high, axis) in [(west, east, 'X'), (south, north, 'Y')] {
                let [low, high] = [*low, *high].map(plane::float);
                if low > high {
                    let [low, high] = [low, high].map(java_float);
                    return Err(IndexError::illegal_argument(format!(
                        "min{axis} must be lower than max{axis}, got {low} > {high}"
                    )));
                }
            }
            let ([west, south], [east, north]) = (spot([*west, *south])?, spot([*east, *north])?);
            out.push(Area::Box([west, east, south, north]));
        }
        Geometry::Circle { centre, metres } => {
            let radius = plane::float(*metres);
            let wrong = |why: &str| {
                let radius = java_float(radius);
                IndexError::illegal_argument(format!("radius must be {why}, got {radius}"))
            };
            if radius <= 0.0 {
                return Err(wrong("bigger than 0"));
            }
            if !radius.is_finite() {
                return Err(wrong("finite"));
            }
            out.push(Area::Disc {
                centre: spot([centre.x, centre.y])?,
                radius: radius.into(),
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

fn spot(place: [f64; 2]) -> Result<[f64; 2], IndexError> {
    plane::rounded(place).map(|place| place.map(f64::from))
}

fn spots(path: &Path) -> Result<Vec<[f64; 2]>, IndexError> {
    path.iter().map(|place| spot([place.x, place.y])).collect()
}

fn line(path: &Path) -> Result<Area, IndexError> {
    let spots = spots(path)?;
    let segments = spots.windows(2).map(|ends| (ends[0], ends[1]));
    Ok(Area::Line(Edges::of(segments.collect())))
}

fn polygon(edges: &[Path]) -> Result<Option<Area>, IndexError> {
    let rings = edges.iter().map(|ring| {
        let mut spots = spots(ring)?;
        // The first place again.
        spots.pop();
        Ok(ring_of(&spots))
    });
    let mut rings = rings.collect::<Result<Vec<_>, IndexError>>()?.into_iter();
    Ok(rings
        .next()
        .map(|shell| Area::Polygon(shell, rings.collect())))
}
