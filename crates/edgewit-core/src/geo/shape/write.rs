//! Shapes as the `fields` option shows them, in the format it asks for.

use serde_json::{Map, Value, json};

use super::{Geometry, Path, Place, Reading, read};
use crate::{aggs::render::java_double, error::IndexError};

/// `value` as `GeoJSON` or, for the format `wkt`, as text: as it was given when it is in that format already.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for another format.
pub fn shown(value: &Value, format: Option<&str>, how: Reading) -> Result<Value, IndexError> {
    let as_text = match format {
        None | Some("geojson") => false,
        Some("wkt") => true,
        Some(other) => {
            return Err(IndexError::illegal_argument(format!(
                "Unrecognized geometry format [{other}]."
            )));
        }
    };
    if as_text == value.is_string() {
        return Ok(value.clone());
    }
    let shape = read(value, how)?;
    Ok(if as_text {
        text(&shape).into()
    } else {
        geojson(&shape)
    })
}

fn geojson(shape: &Geometry) -> Value {
    let (kind, coordinates) = match shape {
        Geometry::Point(place) => ("Point", pair(place)),
        Geometry::MultiPoint(places) => ("MultiPoint", pairs(places)),
        Geometry::Line(path) => ("LineString", pairs(path)),
        Geometry::MultiLine(paths) => ("MultiLineString", lists(paths)),
        Geometry::Polygon(rings) => ("Polygon", lists(rings)),
        Geometry::MultiPolygon(polygons) => (
            "MultiPolygon",
            polygons.iter().map(|rings| lists(rings)).collect(),
        ),
        Geometry::Envelope {
            west,
            east,
            north,
            south,
        } => ("Envelope", json!([[west, north], [east, south]])),
        Geometry::Circle { centre, metres } => {
            return json!({"type": "Circle", "coordinates": pair(centre), "radius": format!("{metres:?}m")});
        }
        Geometry::Collection(shapes) => {
            let inner: Vec<Value> = shapes.iter().map(geojson).collect();
            return json!({"type": "GeometryCollection", "geometries": inner});
        }
    };
    let mut out = Map::new();
    out.insert("type".to_owned(), kind.into());
    out.insert("coordinates".to_owned(), coordinates);
    out.into()
}

fn pair(place: &Place) -> Value {
    let numbers = [Some(place.x), Some(place.y), place.z];
    numbers.into_iter().flatten().collect()
}

fn pairs(places: &[Place]) -> Value {
    places.iter().map(pair).collect()
}

fn lists(paths: &[Path]) -> Value {
    paths.iter().map(|path| pairs(path)).collect()
}

fn text(shape: &Geometry) -> String {
    match shape {
        Geometry::Point(place) => format!("POINT ({})", words(place)),
        Geometry::MultiPoint(places) => format!("MULTIPOINT {}", list(places)),
        Geometry::Line(path) => format!("LINESTRING {}", list(path)),
        Geometry::MultiLine(paths) => {
            format!(
                "MULTILINESTRING {}",
                joined(paths.iter().map(|path| list(path)), ",")
            )
        }
        Geometry::Polygon(rings) => format!("POLYGON {}", area(rings)),
        Geometry::MultiPolygon(polygons) => {
            format!(
                "MULTIPOLYGON {}",
                joined(polygons.iter().map(|rings| area(rings)), ",")
            )
        }
        Geometry::Envelope {
            west,
            east,
            north,
            south,
        } => {
            let sides = [west, east, north, south].map(|side| java_double(*side));
            format!("BBOX ({})", sides.join(", "))
        }
        Geometry::Circle { centre, metres } => {
            format!("CIRCLE ({} {})", words(centre), java_double(*metres))
        }
        Geometry::Collection(shapes) => {
            format!(
                "GEOMETRYCOLLECTION {}",
                joined(shapes.iter().map(text), ",")
            )
        }
    }
}

fn words(place: &Place) -> String {
    let numbers = [Some(place.x), Some(place.y), place.z];
    let words: Vec<String> = numbers.into_iter().flatten().map(java_double).collect();
    words.join(" ")
}

fn joined(parts: impl Iterator<Item = String>, by: &str) -> String {
    format!("({})", parts.collect::<Vec<_>>().join(by))
}

fn list(places: &[Place]) -> String {
    joined(places.iter().map(words), ", ")
}

fn area(rings: &[Path]) -> String {
    joined(rings.iter().map(|ring| list(ring)), ", ")
}
