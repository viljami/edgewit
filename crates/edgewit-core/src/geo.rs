//! `geo_point` fields (ADR 0035): a point is indexed as the keyword `lat,lon`, so `exists` finds it and a geo query
//! tests each document's points from the keyword column. Points are read in OpenSearch's forms: an object with `lat`
//! and `lon`, a `geohash` or a `GeoJSON` point, an array `[lon, lat]`, the text `"lat,lon"`, a geohash, or WKT
//! `POINT (lon lat)`.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/geo-point/>

pub mod bounds;
pub mod cell;
pub mod distance;
pub mod hash;
mod object;
pub mod shape;

use std::sync::Arc;

use num_traits::AsPrimitive;
use serde_json::{Value, json};

use bounds::Bounds;
use cell::Grid;
use distance::Distance;
use shape::area::Area;

/// The Earth's mean radius in metres, as OpenSearch's `GeoUtils.EARTH_MEAN_RADIUS`.
pub(crate) const EARTH_RADIUS: f64 = 6_371_008.771_4;
/// How many steps Lucene's doc values have for a coordinate.
const STEPS: f64 = 4_294_967_296.0;

/// A point in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub lat: f64,
    pub lon: f64,
}

impl Point {
    /// The point as it is indexed.
    #[must_use]
    pub fn indexed(&self) -> String {
        format!("{},{}", self.lat, self.lon)
    }

    /// An indexed point; `None` for text that is not one.
    #[must_use]
    pub fn from_indexed(text: &str) -> Option<Self> {
        let (lat, lon) = text.split_once(',')?;
        Some(Self {
            lat: lat.parse().ok()?,
            lon: lon.parse().ok()?,
        })
    }

    /// The same place with coordinates in range, as OpenSearch's `GeoUtils.normalizePoint` has it: past a pole the point
    /// comes down on the other side.
    pub(crate) fn wrapped(self) -> Self {
        let Self { mut lat, mut lon } = self;
        if lat.abs() > 90.0 {
            lat = around(lat);
            if lat.abs() > 90.0 {
                lat = 180.0_f64.copysign(lat) - lat;
                lon += 180.0;
            }
            lon = around(lon);
        } else if lon.abs() > 180.0 {
            lon = around(lon);
        }
        Self { lat, lon }
    }

    /// The point as `GeoJSON`, as the `fields` option shows it.
    #[must_use]
    pub fn geojson(&self) -> Value {
        json!({"coordinates": [self.lon, self.lat], "type": "Point"})
    }

    /// The point as Lucene's doc values hold it: each coordinate rounded down to one of 2^32 steps.
    #[must_use]
    pub fn stored(&self) -> Self {
        Self::at(self.steps())
    }

    /// The step of the latitude and of the longitude that Lucene's doc values have for the point.
    #[must_use]
    pub fn steps(&self) -> (i32, i32) {
        // A step too far, as of the pole, stays at the last one.
        let down = |degrees: f64, range: f64| -> i32 { (degrees / (range / STEPS)).floor().as_() };
        (down(self.lat, 180.0), down(self.lon, 360.0))
    }

    /// The point at these steps.
    #[must_use]
    pub fn at((lat, lon): (i32, i32)) -> Self {
        Self {
            lat: f64::from(lat) * (180.0 / STEPS),
            lon: f64::from(lon) * (360.0 / STEPS),
        }
    }

    /// The great-circle distance to `other` in metres, as Lucene's `SloppyMath` reckons it: 0 below some centimetres.
    #[must_use]
    pub fn distance(&self, other: &Self) -> f64 {
        let (lat, lon) = (self.lat - other.lat, self.lon - other.lon);
        let (lat1, lat2) = (self.lat.to_radians(), other.lat.to_radians());
        let versed = |degrees: f64| 1.0 - degrees.to_radians().cos();
        let h = versed(lat) + lat1.cos() * lat2.cos() * versed(lon);
        2.0 * EARTH_RADIUS * (h * 0.5).sqrt().min(1.0).asin()
    }
}

/// Why a value is not a point, in OpenSearch's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Not a point in any accepted form; the text is the cause OpenSearch gives.
    Malformed(String),
    /// A latitude or longitude out of range; the text is the cause OpenSearch gives.
    OutOfRange(String),
}

/// Reads a point in any of OpenSearch's forms; `field` names it in an out-of-range error.
///
/// # Errors
///
/// [`Refusal`] for a value that is no point, or one with a coordinate out of range.
pub fn parse(value: &Value, field: &str) -> Result<Point, Refusal> {
    checked(parse_any(value)?, field)
}

/// `point`, whose coordinates must be in range.
///
/// # Errors
///
/// [`Refusal::OutOfRange`], which names the `field`.
pub(crate) fn checked(point: Point, field: &str) -> Result<Point, Refusal> {
    if !(-90.0..=90.0).contains(&point.lat) {
        return Err(Refusal::OutOfRange(format!(
            "illegal latitude value [{:?}] for {field}",
            point.lat
        )));
    }
    if !(-180.0..=180.0).contains(&point.lon) {
        return Err(Refusal::OutOfRange(format!(
            "illegal longitude value [{:?}] for {field}",
            point.lon
        )));
    }
    Ok(point)
}

/// Reads a point as an index has it: one with a coordinate out of range, which only a field with `ignore_malformed` takes,
/// is brought into it. `None` for a value that is no point.
#[must_use]
pub fn parse_wrapped(value: &Value) -> Option<Point> {
    parse_any(value).ok().map(Point::wrapped)
}

/// Reads a point in any of the forms, whatever its coordinates.
///
/// # Errors
///
/// [`Refusal::Malformed`] for a value that is no point.
pub fn parse_any(value: &Value) -> Result<Point, Refusal> {
    Ok(match value {
        Value::Object(object) => object::read(object)?,
        Value::Array(items) => match items.as_slice() {
            [lon, lat] | [lon, lat, _] => Point {
                lat: number(lat)
                    .ok_or_else(|| Refusal::Malformed("numeric value expected".into()))?,
                lon: number(lon)
                    .ok_or_else(|| Refusal::Malformed("numeric value expected".into()))?,
            },
            _ => return Err(Refusal::Malformed("geo_point expected".into())),
        },
        Value::String(text) => text_point(text.trim())?,
        _ => return Err(Refusal::Malformed("geo_point expected".into())),
    })
}

/// `degrees` on a circle of 360, from just above -180 to 180.
fn around(degrees: f64) -> f64 {
    let rest = degrees.rem_euclid(360.0);
    if rest > 180.0 { rest - 360.0 } else { rest }
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
    .filter(|number: &f64| number.is_finite())
}

/// A point in a text: WKT, `lat,lon` with an altitude or without, or a geohash.
fn text_point(text: &str) -> Result<Point, Refusal> {
    let refused = |why: String| Err(Refusal::Malformed(why));
    if text.to_lowercase().contains("point") {
        return wkt(text).ok_or_else(|| Refusal::Malformed("Invalid WKT format".into()));
    }
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    let number = |part: &str| part.parse().ok().filter(|number: &f64| number.is_finite());
    match parts.as_slice() {
        [_] => hash::corner(text),
        [lat, lon] | [lat, lon, _] => match (number(lat), number(lon)) {
            (Some(lat), Some(lon)) => Ok(Point { lat, lon }),
            (None, _) => refused("latitude must be a number".into()),
            _ => refused("longitude must be a number".into()),
        },
        _ => refused(format!(
            "failed to parse [{text}], expected 2 or 3 coordinates but found: [{}]",
            parts.len()
        )),
    }
}

/// The point of `POINT (lon lat)`, with an altitude or without.
fn wkt(text: &str) -> Option<Point> {
    let (kind, rest) = text.split_once('(')?;
    let numbers = rest.trim_end().strip_suffix(')')?.split_whitespace();
    let numbers: Vec<f64> = numbers.map(str::parse).collect::<Result<_, _>>().ok()?;
    let ([lon, lat] | [lon, lat, _]) = *numbers.as_slice() else {
        return None;
    };
    let is_point = kind.trim().eq_ignore_ascii_case("point");
    (is_point && lat.abs() <= 90.0 && lon.abs() <= 180.0).then_some(Point { lat, lon })
}

/// The area a geo query matches.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Box(Bounds),
    /// The points within `metres` of `centre`.
    Circle {
        centre: Point,
        metres: f64,
    },
    /// The points as far away as `from`, and nearer than `to`, as doc values hold them.
    Ring {
        distance: Distance,
        from: f64,
        to: f64,
    },
    /// The points in a cell of a grid, and in `bounds`, as doc values hold them.
    Cell {
        bounds: Option<Bounds>,
        grid: Grid,
        precision: u8,
        cell: i64,
    },
    /// The points in one of these, a point being where the index has it.
    Areas(Arc<[Area]>),
}

impl Shape {
    #[must_use]
    pub fn contains(&self, point: &Point) -> bool {
        match self {
            Self::Box(bounds) => bounds.contains(point),
            Self::Circle { centre, metres } => centre.distance(point) <= *metres,
            Self::Ring { distance, from, to } => {
                let away = distance.to(&point.stored());
                *from <= away && away < *to
            }
            Self::Cell {
                bounds,
                grid,
                precision,
                cell,
            } => {
                let point = point.stored();
                grid.cell(&point, *precision) == *cell
                    && bounds.is_none_or(|bounds| bounds.contains(&point))
            }
            Self::Areas(areas) => {
                let Point { lat, lon } = point.stored();
                areas.iter().any(|area| area.contains([lon, lat]))
            }
        }
    }
}

/// A distance such as `200km` or `12.5mi` in metres; a bare number is metres.
#[must_use]
pub fn metres(text: &str) -> Option<f64> {
    const UNITS: [(&str, f64); 14] = [
        ("nmi", 1852.0),
        ("NM", 1852.0),
        ("km", 1000.0),
        ("kilometers", 1000.0),
        ("mm", 0.001),
        ("cm", 0.01),
        ("mi", 1609.344),
        ("miles", 1609.344),
        ("yd", 0.9144),
        ("yards", 0.9144),
        ("ft", 0.3048),
        ("feet", 0.3048),
        ("in", 0.0254),
        ("m", 1.0),
    ];
    let text = text.trim();
    let (number, scale) = UNITS
        .iter()
        .find_map(|(unit, scale)| text.strip_suffix(unit).map(|number| (number, *scale)))
        .unwrap_or((text.strip_suffix("meters").unwrap_or(text), 1.0));
    number
        .trim()
        .parse::<f64>()
        .ok()
        .map(|number| number * scale)
}

#[cfg(test)]
mod tests;
