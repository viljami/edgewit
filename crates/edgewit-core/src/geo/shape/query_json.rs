//! `GeoJSON` as a query has it.

use serde_json::{Map, Value};

use super::{Geometry, Path, Place, coordinates::Coordinates, json, read_query};
use crate::{aggs::render::java_double, error::IndexError, geo};

/// Reads a shape.
///
/// # Errors
///
/// OpenSearch's, as if the `type` came first.
pub(super) fn read(shape: &Map<String, Value>) -> Result<Geometry, IndexError> {
    let kind = shape.get("type").map(word).transpose()?.map(|kind| {
        let lower = kind.to_lowercase();
        (lower, kind)
    });
    let coordinates = match shape.get("coordinates") {
        None => None,
        Some(Value::Object(_)) => {
            return Err(IndexError::parse(
                "coordinates cannot be specified as objects",
            ));
        }
        Some(value) => Some(Coordinates::read(value)?),
    };
    let geometries = shape.get("geometries").map(geometries).transpose()?;
    let radius = shape.get("radius").map(word).transpose()?;
    let radius = radius
        .map(|text| geo::distance::metres(&text))
        .transpose()?;
    if let Some(radius) = radius.filter(|radius| *radius < 0.0) {
        return Err(IndexError::illegal_argument(format!(
            "Circle radius [{}] cannot be negative",
            java_double(radius)
        )));
    }
    // A query's areas are read the same way, whatever their orientation.
    if let Some(given) = shape.get("orientation") {
        json::orientation(&word(given)?)?;
    }
    let kind = match kind {
        Some((lower, _)) if KNOWN.contains(&lower.as_str()) => {
            if lower == "bbox" {
                "envelope".to_owned()
            } else {
                lower
            }
        }
        Some((_, given)) => return Err(unknown(&given)),
        None if geometries.is_some() => "geometrycollection".to_owned(),
        None if radius.is_some() => "circle".to_owned(),
        None => return Err(IndexError::parse("shape type not included")),
    };
    let is_area = matches!(kind.as_str(), "polygon" | "multipolygon");
    let misplaced = [
        (
            "geometries",
            geometries.is_some() && kind != "geometrycollection",
        ),
        ("radius", radius.is_some() && kind != "circle"),
        ("orientation", shape.contains_key("orientation") && !is_area),
    ];
    if let Some((name, _)) = misplaced.iter().find(|(_, given)| *given) {
        return Err(IndexError::parse(format!(
            "cannot have [{name}] with type set to [{kind}]"
        )));
    }
    if kind == "geometrycollection" {
        return geometries
            .map(Geometry::Collection)
            .ok_or_else(|| IndexError::parse("geometries not included"));
    }
    let Some(coordinates) = coordinates else {
        return Err(IndexError::parse("coordinates not included"));
    };
    build(&kind, &coordinates, radius)
}

const KNOWN: [&str; 10] = [
    "point",
    "multipoint",
    "linestring",
    "multilinestring",
    "polygon",
    "multipolygon",
    "envelope",
    "bbox",
    "circle",
    "geometrycollection",
];

/// The type that `text` names, in lower case.
///
/// # Errors
///
/// OpenSearch's for one it does not know.
pub(super) fn known(text: &str) -> Result<String, IndexError> {
    let lower = text.to_lowercase();
    if KNOWN.contains(&lower.as_str()) {
        Ok(lower)
    } else {
        Err(unknown(text))
    }
}

fn unknown(kind: &str) -> IndexError {
    IndexError::illegal_argument(format!("unknown geo_shape [{kind}]"))
}

fn word(value: &Value) -> Result<String, IndexError> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Number(_) | Value::Bool(_) => Ok(value.to_string()),
        _ => Err(super::no_shape()),
    }
}

fn geometries(value: &Value) -> Result<Vec<Geometry>, IndexError> {
    let items = value
        .as_array()
        .ok_or_else(|| IndexError::parse("geometries must be an array of geojson objects"))?;
    let read = items
        .iter()
        .map(read_query)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(read.into_iter().flatten().collect())
}

fn build(
    kind: &str,
    coordinates: &Coordinates,
    radius: Option<f64>,
) -> Result<Geometry, IndexError> {
    Ok(match kind {
        "point" => Geometry::Point(point(coordinates)?),
        "multipoint" => Geometry::MultiPoint(points(coordinates)?),
        "linestring" => Geometry::Line(line(coordinates)?),
        "multilinestring" => {
            let lines = list(coordinates);
            if lines.is_empty() {
                return Err(IndexError::parse(
                    "invalid number of lines in MultiLineString (found [0] - must be >= 1)",
                ));
            }
            Geometry::MultiLine(lines.iter().map(line).collect::<Result<_, _>>()?)
        }
        "polygon" => Geometry::Polygon(polygon(coordinates)?),
        "multipolygon" => {
            let areas = list(coordinates).iter().map(polygon);
            Geometry::MultiPolygon(areas.collect::<Result<_, _>>()?)
        }
        "circle" => Geometry::Circle {
            centre: point(coordinates)?,
            metres: radius.ok_or_else(|| IndexError::parse("radius is not specified"))?,
        },
        _ => {
            let corners = list(coordinates);
            let [first, second] = corners else {
                return Err(IndexError::parse(format!(
                    "invalid number of points [{}] provided for geo_shape [envelope] when expecting an array of 2 \
                     coordinates",
                    corners.len()
                )));
            };
            let (first, second) = (point(first)?, point(second)?);
            json::envelope(first.x, second.x, first.y, second.y)?
        }
    })
}

/// The items of a list; none for a place.
fn list(coordinates: &Coordinates) -> &[Coordinates] {
    match coordinates {
        Coordinates::Place(_) => &[],
        Coordinates::List(items) => items,
    }
}

fn point(coordinates: &Coordinates) -> Result<Place, IndexError> {
    match coordinates {
        Coordinates::Place(place) => Ok(*place),
        Coordinates::List(items) if items.is_empty() => Err(IndexError::parse(
            "invalid number of points (0) provided when expecting a single coordinate ([lat, lng])",
        )),
        Coordinates::List(_) => Err(IndexError::parse(
            "multipoint data provided when single point data expected.",
        )),
    }
}

fn points(coordinates: &Coordinates) -> Result<Vec<Place>, IndexError> {
    match coordinates {
        Coordinates::Place(_) => Err(IndexError::parse(
            "single coordinate found when expecting an array of coordinates. change type to point or change data to \
             an array of >0 coordinates",
        )),
        Coordinates::List(items) if items.is_empty() => Err(IndexError::parse(
            "no data provided for multipoint object when expecting >0 points (e.g., [[lat, lng]] or [[lat, lng], ...])",
        )),
        Coordinates::List(items) => items.iter().map(point).collect(),
    }
}

fn line(coordinates: &Coordinates) -> Result<Path, IndexError> {
    let items = list(coordinates);
    if items.len() < 2 {
        return Err(IndexError::parse(too_short(items.len())));
    }
    items.iter().map(point).collect()
}

/// Why a line of `found` places is none.
pub(super) fn too_short(found: usize) -> String {
    format!("invalid number of points in LineString (found [{found}] - must be >= 2)")
}

fn polygon(coordinates: &Coordinates) -> Result<Vec<Path>, IndexError> {
    let rings = list(coordinates);
    if rings.is_empty() {
        return Err(IndexError::parse(
            "invalid LinearRing provided for type polygon. Linear ring must be an array of coordinates",
        ));
    }
    rings.iter().map(ring).collect()
}

fn ring(coordinates: &Coordinates) -> Result<Path, IndexError> {
    let items = match coordinates {
        Coordinates::Place(_) => {
            return Err(IndexError::parse(
                "Invalid LinearRing found. Found a single coordinate when expecting a coordinate array",
            ));
        }
        Coordinates::List(items) if items.is_empty() => {
            return Err(IndexError::parse(
                "Invalid LinearRing found. No coordinate array provided",
            ));
        }
        Coordinates::List(items) => items,
    };
    if items.len() < 4 {
        return Err(IndexError::parse(format!(
            "invalid number of points in LinearRing (found [{}] - must be >= [4])",
            items.len()
        )));
    }
    let ring = items.iter().map(point).collect::<Result<Path, _>>()?;
    is_closed(&ring)?;
    Ok(ring)
}

/// Refuses a ring that is open.
///
/// # Errors
///
/// OpenSearch's.
pub(super) fn is_closed(ring: &[Place]) -> Result<(), IndexError> {
    match (ring.first(), ring.last()) {
        (Some(first), Some(last)) if first.is_at(last) => Ok(()),
        _ => Err(IndexError::parse(
            "invalid LinearRing found (coordinates are not closed)",
        )),
    }
}
