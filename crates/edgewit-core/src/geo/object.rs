//! A point written as an object: `lat` and `lon`, a `geohash`, or a `GeoJSON` point with `type` and `coordinates`.

use serde_json::{Map, Value};

use super::{Point, Refusal, hash, number};

/// Reads a point from `object`.
///
/// # Errors
///
/// [`Refusal::Malformed`] in OpenSearch's words.
pub(super) fn read(object: &Map<String, Value>) -> Result<Point, Refusal> {
    let refused = |reason: &str| Err(Refusal::Malformed(reason.to_owned()));
    let has = |keys: [&str; 2]| object.keys().all(|key| keys.contains(&key.as_str()));
    if object.is_empty() {
        return refused("token [END_OBJECT] not allowed");
    }
    if has(["lat", "lon"]) {
        return Ok(Point {
            lat: coordinate(object, "lat")?,
            lon: coordinate(object, "lon")?,
        });
    }
    if has(["geohash", "geohash"]) {
        return match object.get("geohash") {
            Some(Value::String(text)) => hash::corner(text),
            _ => refused("geohash must be a string"),
        };
    }
    if has(["type", "coordinates"]) {
        return geojson(object);
    }
    refused("field must be either [lon|lat], [type|coordinates], or [geohash]")
}

fn coordinate(object: &Map<String, Value>, key: &str) -> Result<f64, Refusal> {
    let reason = match object.get(key) {
        None => format!("field [{key}] missing"),
        Some(value @ (Value::Number(_) | Value::String(_))) => match number(value) {
            Some(number) => return Ok(number),
            None => "[lon] and [lat] must be valid double values".to_owned(),
        },
        Some(_) => format!("{key} must be a number"),
    };
    Err(Refusal::Malformed(reason))
}

fn geojson(object: &Map<String, Value>) -> Result<Point, Refusal> {
    let refused = |reason: &str| Err(Refusal::Malformed(reason.to_owned()));
    match object.get("type") {
        None => return refused("field [type] missing"),
        Some(Value::String(kind)) if kind.eq_ignore_ascii_case("Point") => {}
        Some(_) => return refused("type must be Point"),
    }
    let coordinates = match object.get("coordinates") {
        None => return refused("field [coordinates] missing"),
        Some(coordinates) => coordinates.as_array().map(Vec::as_slice),
    };
    match coordinates {
        Some(
            [Value::Number(lon), Value::Number(lat)] | [Value::Number(lon), Value::Number(lat), _],
        ) => Ok(Point {
            lat: lat.as_f64().unwrap_or_default(),
            lon: lon.as_f64().unwrap_or_default(),
        }),
        Some([] | [_]) => refused("[geo_point] field type should have at least two dimensions"),
        _ => refused("numeric value expected"),
    }
}
