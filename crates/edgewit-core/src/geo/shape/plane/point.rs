//! The values of an `xy_point` field: an object with `x` and `y` or with a `GeoJSON` point, a list of numbers, or a text,
//! `x,y` or WKT. A third number is an altitude, which nothing reads.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/xy-point/>

use num_traits::AsPrimitive;
use serde_json::{Map, Value, json};

use crate::{
    aggs::render::java_double,
    document::cause,
    error::{ErrorKind, IndexError},
    geo::shape::{Dialect, Geometry, Place, Reading, Surface, wkt},
    java_number,
    search::describe::java_float,
};

/// Reads the point `value`.
///
/// # Errors
///
/// OpenSearch's cause for a value that is no point.
pub fn read(value: &Value, ignore_z: bool) -> Result<Place, IndexError> {
    let how = Heights(ignore_z);
    match value {
        Value::Object(object) => how.of_object(object),
        Value::Array(items) => how.of_list(items),
        Value::String(text) if text.to_lowercase().contains("point") => how.of_wkt(text),
        Value::String(text) => how.of_text(text),
        _ => Err(no_point()),
    }
}

/// The points of `value`, a list of them or one, as `GeoJSON` or, with `as_text`, as WKT; none when one is no point.
#[must_use]
pub fn shown(value: &Value, as_text: bool) -> Vec<Value> {
    let mut places = Vec::new();
    if !add(value, &mut places) {
        return Vec::new();
    }
    let show = |place: Place| {
        if as_text {
            let [x, y] = [place.x, place.y].map(java_double);
            return format!("POINT ({x} {y})").into();
        }
        json!({"coordinates": [place.x, place.y], "type": "Point"})
    };
    places.into_iter().map(show).collect()
}

/// The points of `value`, a list of them or one, as Java writes them.
#[must_use]
pub fn stored(value: &Value) -> Vec<Value> {
    let mut places = Vec::new();
    add(value, &mut places);
    let show = |place: &Place| {
        let [x, y] = [place.x, place.y].map(|number| java_float(number.as_()));
        format!("XYPoint({x},{y})").into()
    };
    places.iter().map(show).collect()
}

fn add(value: &Value, out: &mut Vec<Place>) -> bool {
    match value {
        Value::Array(items) if !items.first().is_some_and(Value::is_number) => {
            items.iter().all(|item| add(item, out))
        }
        _ => read(value, true).map(|place| out.push(place)).is_ok(),
    }
}

/// The error for a value in no form of a point.
#[must_use]
pub fn no_point() -> IndexError {
    IndexError::parse("expecting xy_point as an array, a string, or an object format")
}

fn refused<T>(why: impl Into<String>) -> Result<T, IndexError> {
    Err(IndexError::parse(why))
}

const fn at(x: f64, y: f64) -> Place {
    Place { x, y, z: None }
}

/// Whether altitudes are passed over, instead of refused.
#[derive(Clone, Copy)]
struct Heights(bool);

impl Heights {
    fn check(self, height: Option<f64>) -> Result<(), IndexError> {
        match height.filter(|_| !self.0) {
            Some(height) => refused(format!(
                "Exception parsing coordinates: found Z value [{height:?}] but [ignore_z_value] parameter is [false]"
            )),
            None => Ok(()),
        }
    }

    fn of_object(self, object: &Map<String, Value>) -> Result<Place, IndexError> {
        let has = |names: [&str; 2]| object.keys().any(|name| names.contains(&name.as_str()));
        let only = |names: [&str; 2]| object.keys().all(|name| names.contains(&name.as_str()));
        if object.is_empty() {
            return refused("token [END_OBJECT] not allowed");
        }
        if has(["x", "y"]) && only(["x", "y"]) {
            return Ok(at(coordinate(object, "x")?, coordinate(object, "y")?));
        }
        if !only(["type", "coordinates"]) {
            return refused("field must be either [x|y], or [type|coordinates]");
        }
        match object.get("type") {
            None => return refused("field [type] missing"),
            Some(Value::String(kind)) if kind.eq_ignore_ascii_case("point") => {}
            Some(Value::String(_)) => return refused("type must be Point"),
            Some(_) => return refused("type must be a string"),
        }
        match object.get("coordinates") {
            None => refused("field [coordinates] missing"),
            Some(Value::Array(items)) => self.of_coordinates(items),
            Some(_) => refused("coordinates must be an array"),
        }
    }

    fn of_coordinates(self, items: &[Value]) -> Result<Place, IndexError> {
        let mut numbers = Vec::with_capacity(3);
        for item in items {
            match item.as_f64() {
                Some(_) if numbers.len() == 3 => {
                    return refused("[xy_point] field type does not accept more than 3 values");
                }
                Some(number) => numbers.push(number),
                None => return refused("numeric value expected"),
            }
        }
        self.check(numbers.get(2).copied())?;
        match numbers.as_slice() {
            [x, y, ..] => Ok(at(*x, *y)),
            _ => refused("[xy_point] field type should have at least two dimensions"),
        }
    }

    /// A point that is a list itself, whose first item is a number.
    fn of_list(self, items: &[Value]) -> Result<Place, IndexError> {
        let missing = || cause::no_token("END_ARRAY");
        let x = items.first().and_then(Value::as_f64).ok_or_else(no_point)?;
        let y = match items.get(1).ok_or_else(missing)? {
            Value::Number(number) => number.as_f64().unwrap_or(f64::INFINITY),
            Value::String(text) => {
                java_number::parse_double(text).ok_or_else(|| IndexError::number_format(text))?
            }
            other => return Err(cause::no_number(other)),
        };
        match items.get(2) {
            None => {}
            Some(Value::Number(height)) => self.check(height.as_f64())?,
            Some(_) => return refused("field type does not accept > 3 dimensions"),
        }
        if items.len() > 3 {
            return Err(no_point());
        }
        Ok(at(x, y))
    }

    fn of_text(self, text: &str) -> Result<Place, IndexError> {
        let mut parts: Vec<&str> = text.split(',').collect();
        // Java leaves out the empty parts at the end, but for a text that has no comma.
        while !text.is_empty() && parts.last().is_some_and(|part| part.is_empty()) {
            parts.pop();
        }
        if parts.len() > 3 {
            return refused(format!(
                "expected 2 or 3 coordinates, but found: [{}]",
                parts.len()
            ));
        }
        let number = |part: &str| java_number::parse_double(part.trim());
        if let Some(height) = parts.get(2) {
            let read = number(height).ok_or_else(|| IndexError::number_format(height.trim()))?;
            self.check(Some(read))?;
        }
        let part = |index: usize, name: &str| {
            let part = parts.get(index).ok_or_else(|| {
                IndexError::of_kind(
                    ErrorKind::ArrayIndexOutOfBoundsException,
                    format!("Index {index} out of bounds for length {index}"),
                )
            })?;
            number(part).ok_or_else(|| IndexError::parse(format!("[{name}] must be a number")))
        };
        Ok(at(part(0, "x")?, part(1, "y")?))
    }

    fn of_wkt(self, text: &str) -> Result<Place, IndexError> {
        let how = Dialect::Field(Reading {
            on: Surface::Plane,
            right: true,
            coerce: false,
            ignore_z: true,
        });
        let shape = wkt::read(text, how).ok().flatten();
        match shape {
            Some(Geometry::Point(place)) if self.0 || place.z.is_none() => Ok(at(place.x, place.y)),
            Some(Geometry::MultiPoint(_)) => refused(
                "[xy_point] supports only POINT among WKT primitives, but found [MULTIPOINT]",
            ),
            _ => refused(format!("Invalid WKT format, [{text}]")),
        }
    }
}

fn coordinate(object: &Map<String, Value>, name: &str) -> Result<f64, IndexError> {
    let text = match object.get(name) {
        None => return refused(format!("field [{name}] missing")),
        Some(Value::Number(number)) => return Ok(number.as_f64().unwrap_or(f64::INFINITY)),
        Some(Value::String(text)) => text,
        Some(_) => return refused(format!("{name} must be a number")),
    };
    java_number::parse_double(text).ok_or_else(|| {
        IndexError::parse("[x] and [y] must be valid double values")
            .with_caused_by(IndexError::number_format(text))
    })
}

#[cfg(test)]
mod tests;
