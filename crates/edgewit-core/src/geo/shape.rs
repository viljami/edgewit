//! `geo_shape` values (ADR 0199): points, lines and areas, read from `GeoJSON` or WKT.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/geo-shape/>
//!
//! OpenSearch reads the shape of a document and that of a query with two parsers, which refuse different things in different
//! words: [`Dialect`] says which one reads. [`pieces`] cuts what a document has into points, lines and triangles for the
//! index, and [`area`] is what a query compares them with.

use serde_json::Value;

use crate::error::{ErrorKind, IndexError};

pub mod area;
pub mod cells;
mod coordinates;
mod json;
pub mod pieces;
pub mod plane;
pub mod query;
mod query_json;
mod rings;
mod wkt;
mod write;

pub use write::shown;

/// A place in degrees, or on a flat map: the longitude, the latitude, and a height that is only shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub z: Option<f64>,
}

impl Place {
    /// Whether both are at the same longitude and latitude.
    fn is_at(&self, other: &Self) -> bool {
        self.x.to_bits() == other.x.to_bits() && self.y.to_bits() == other.y.to_bits()
    }
}

/// The places of a line, or of the edge of an area or of a hole in it, whose last place is the first.
pub type Path = Vec<Place>;

#[derive(Debug, Clone, PartialEq)]
pub enum Geometry {
    Point(Place),
    MultiPoint(Vec<Place>),
    Line(Path),
    MultiLine(Vec<Path>),
    /// The edge of the area, then those of its holes.
    Polygon(Vec<Path>),
    MultiPolygon(Vec<Vec<Path>>),
    /// A box; it crosses the antimeridian when `west` is east of `east`.
    Envelope {
        west: f64,
        east: f64,
        north: f64,
        south: f64,
    },
    Circle {
        centre: Place,
        metres: f64,
    },
    Collection(Vec<Self>),
}

/// What the places of a shape are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    /// The Earth, by longitude and latitude: `geo_shape`.
    Globe,
    /// A flat map, whose coordinates are any numbers: `xy_point` and `xy_shape`.
    Plane,
}

impl Surface {
    /// The place that an index has as `spot`.
    #[must_use]
    pub fn place(self, spot: pieces::Spot) -> [f64; 2] {
        match self {
            Self::Globe => pieces::degrees(spot),
            Self::Plane => plane::place(spot),
        }
    }
}

/// How a field reads its shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    /// What the places are on.
    pub on: Surface,
    /// The outer edge of an area goes counterclockwise unless the shape says otherwise.
    pub right: bool,
    /// Whether to close a ring that is open.
    pub coerce: bool,
    /// Whether a height is left out, instead of refused.
    pub ignore_z: bool,
}

/// Which of OpenSearch's parsers reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dialect {
    Field(Reading),
    Query,
}

/// Reads the shape a document has in a field.
///
/// # Errors
///
/// OpenSearch's cause for a value that is no shape.
pub fn read(value: &Value, how: Reading) -> Result<Geometry, IndexError> {
    let shape = match value {
        Value::Object(shape) => json::read(shape, how),
        Value::String(text) => wkt::read(text, Dialect::Field(how)).and_then(|shape| {
            shape.ok_or_else(|| IndexError::illegal_argument("the shape must not be EMPTY"))
        }),
        _ => Err(no_shape()),
    }?;
    if !how.ignore_z
        && let Some(height) = shape.height()
    {
        return Err(IndexError::illegal_argument(format!(
            "found Z value [{height:?}] but [ignore_z_value] parameter is [false]"
        )));
    }
    Ok(shape)
}

/// Reads the `shape` of a query; `None` for an empty one.
///
/// # Errors
///
/// OpenSearch's for a value that is no shape.
pub fn read_query(value: &Value) -> Result<Option<Geometry>, IndexError> {
    match value {
        Value::Null => Ok(None),
        Value::Object(shape) => query_json::read(shape).map(Some),
        Value::String(text) => wkt::read(text, Dialect::Query),
        _ => Err(no_shape()),
    }
}

/// The error for a value that is neither an object nor a text.
#[must_use]
pub fn no_shape() -> IndexError {
    IndexError::parse("shape must be an object consisting of type and coordinates")
}

fn invalid(reason: impl Into<String>) -> IndexError {
    IndexError::of_kind(ErrorKind::InvalidShapeException, reason)
}

/// Checks a place that is not brought into range.
pub(crate) fn in_range(x: f64, y: f64) -> Result<(), IndexError> {
    for (name, value, most) in [("latitude", y, 90.0), ("longitude", x, 180.0)] {
        if !(-most..=most).contains(&value) {
            return Err(IndexError::illegal_argument(format!(
                "invalid {name} {value:?}; must be between -{most:?} and {most:?}"
            )));
        }
    }
    Ok(())
}

impl Geometry {
    /// The first height in the shape.
    fn height(&self) -> Option<f64> {
        let of = |places: &[Place]| places.iter().find_map(|place| place.z);
        match self {
            Self::Point(place) | Self::Circle { centre: place, .. } => place.z,
            Self::MultiPoint(places) | Self::Line(places) => of(places),
            Self::MultiLine(paths) | Self::Polygon(paths) => paths.iter().find_map(|path| of(path)),
            Self::MultiPolygon(polygons) => polygons.iter().flatten().find_map(|path| of(path)),
            Self::Envelope { .. } => None,
            Self::Collection(shapes) => shapes.iter().find_map(Self::height),
        }
    }
}

#[cfg(test)]
mod tests;
