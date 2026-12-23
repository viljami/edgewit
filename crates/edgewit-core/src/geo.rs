//! `geo_point` fields (ADR 0035): a point is indexed as the keyword `lat,lon`, so `exists` finds it and a geo query
//! tests each document's points from the keyword column. Points are read in OpenSearch's forms: an object with `lat`
//! and `lon`, an array `[lon, lat]`, the text `"lat,lon"`, a geohash, or WKT `POINT (lon lat)`.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/geo-point/>

use serde_json::{Value, json};

/// The Earth's mean radius in metres, as OpenSearch's `GeoUtils.EARTH_MEAN_RADIUS`.
const EARTH_RADIUS: f64 = 6_371_008.771_4;
/// The geohash alphabet.
const BASE32: &[u8] = b"0123456789bcdefghjkmnpqrstuvwxyz";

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
    fn wrapped(self) -> Self {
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
        const STEPS: f64 = 4_294_967_296.0;
        let down = |degrees: f64, range: f64| {
            let step = range / STEPS;
            let most = range / 2.0 - step;
            ((degrees / step).floor() * step).min(most)
        };
        Self {
            lat: down(self.lat, 180.0),
            lon: down(self.lon, 360.0),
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
    let point = read(value)?;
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
    read(value).ok().map(Point::wrapped)
}

/// Reads a point in any of the forms, whatever its coordinates.
fn read(value: &Value) -> Result<Point, Refusal> {
    Ok(match value {
        Value::Object(object) => {
            let coordinate = |key: &str| object.get(key).and_then(number);
            match (coordinate("lat"), coordinate("lon")) {
                (Some(lat), Some(lon)) if object.len() == 2 => Point { lat, lon },
                _ => {
                    return Err(Refusal::Malformed(
                        "field [lat] and [lon] must be valid numbers".into(),
                    ));
                }
            }
        }
        Value::Array(items) => match items.as_slice() {
            [lon, lat] | [lon, lat, _] => Point {
                lat: number(lat)
                    .ok_or_else(|| Refusal::Malformed("numeric value expected".into()))?,
                lon: number(lon)
                    .ok_or_else(|| Refusal::Malformed("numeric value expected".into()))?,
            },
            _ => {
                return Err(Refusal::Malformed(
                    "[geo_point] field type does not accept > 3 dimensions".into(),
                ));
            }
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

fn text_point(text: &str) -> Result<Point, Refusal> {
    if let Some(inner) = text
        .strip_prefix("POINT")
        .map(str::trim)
        .and_then(|rest| rest.strip_prefix('('))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let mut parts = inner.split_whitespace().map(str::parse::<f64>);
        if let (Some(Ok(lon)), Some(Ok(lat)), None) = (parts.next(), parts.next(), parts.next()) {
            return if lat.abs() <= 90.0 && lon.abs() <= 180.0 {
                Ok(Point { lat, lon })
            } else {
                Err(Refusal::Malformed("Invalid WKT format".into()))
            };
        }
        return Err(Refusal::Malformed(format!(
            "expected number but found: {inner}"
        )));
    }
    if let Some((lat, lon)) = text.split_once(',') {
        return match (lat.trim().parse::<f64>(), lon.trim().parse::<f64>()) {
            (Ok(lat), Ok(lon)) if lat.is_finite() && lon.is_finite() => Ok(Point { lat, lon }),
            _ => Err(Refusal::Malformed(format!(
                "unsupported symbol [,] in geohash [{text}]"
            ))),
        };
    }
    geohash(text)
}

/// The south-west corner of the cell when `text` is a geohash, which a `missing` value means by one.
#[must_use]
pub fn corner(text: &str) -> Option<Point> {
    let [lat, lon] = cell(text).ok()?;
    Some(Point {
        lat: lat.0,
        lon: lon.0,
    })
}

/// The centre of a geohash cell.
fn geohash(text: &str) -> Result<Point, Refusal> {
    let [lat, lon] = cell(text)?;
    Ok(Point {
        lat: f64::midpoint(lat.0, lat.1),
        lon: f64::midpoint(lon.0, lon.1),
    })
}

/// The latitudes and longitudes of a geohash cell.
fn cell(text: &str) -> Result<[(f64, f64); 2], Refusal> {
    if text.is_empty() || text.len() > 12 {
        return Err(Refusal::Malformed(format!("unsupported geohash [{text}]")));
    }
    let (mut lat, mut lon) = ((-90.0_f64, 90.0_f64), (-180.0_f64, 180.0_f64));
    let mut even = true;
    for symbol in text.bytes() {
        let index = BASE32
            .iter()
            .position(|known| *known == symbol.to_ascii_lowercase())
            .ok_or_else(|| {
                Refusal::Malformed(format!(
                    "unsupported symbol [{}] in geohash [{text}]",
                    char::from(symbol)
                ))
            })?;
        for bit in (0..5).rev() {
            let range = if even { &mut lon } else { &mut lat };
            let middle = f64::midpoint(range.0, range.1);
            if index >> bit & 1 == 1 {
                range.0 = middle;
            } else {
                range.1 = middle;
            }
            even = !even;
        }
    }
    Ok([lat, lon])
}

/// The area a geo query matches.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// A box, edges included; it crosses the antimeridian when `left` is east of `right`.
    Box {
        top: f64,
        left: f64,
        bottom: f64,
        right: f64,
    },
    /// The points within `metres` of `centre`.
    Circle { centre: Point, metres: f64 },
}

impl Shape {
    #[must_use]
    pub fn contains(&self, point: &Point) -> bool {
        match *self {
            Self::Box {
                top,
                left,
                bottom,
                right,
            } => {
                let lon = if left <= right {
                    (left..=right).contains(&point.lon)
                } else {
                    point.lon >= left || point.lon <= right
                };
                (bottom..=top).contains(&point.lat) && lon
            }
            Self::Circle { centre, metres } => centre.distance(point) <= metres,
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
