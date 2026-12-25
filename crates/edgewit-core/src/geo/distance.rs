//! How far places are from one, for the `geo_distance` aggregation.

use super::{EARTH_RADIUS, Point};
use crate::{error::IndexError, java_number};

/// The units of `unit`, with their length in metres.
const UNITS: [(&[&str], f64); 9] = [
    (&["in", "inch"], 0.0254),
    (&["yd", "yards"], 0.9144),
    (&["ft", "feet"], 0.3048),
    (&["km", "kilometers"], 1000.0),
    (&["NM", "nmi", "nauticalmiles"], 1852.0),
    (&["mm", "millimeters"], 0.001),
    (&["cm", "centimeters"], 0.01),
    (&["mi", "miles"], 1609.344),
    (&["m", "meters"], 1.0),
];

/// How many metres the unit called `name` has.
#[must_use]
pub fn unit(name: &str) -> Option<f64> {
    UNITS
        .iter()
        .find(|(names, _)| names.contains(&name))
        .map(|(_, metres)| *metres)
}

/// A distance such as `200km` or `12.5mi` in metres; a bare number is metres.
///
/// # Errors
///
/// Java's `NumberFormatException` for a number that is none.
pub fn metres(text: &str) -> Result<f64, IndexError> {
    metres_in(text, 1.0)
}

/// As [`metres`], where a bare number is in units of `unit` metres.
///
/// # Errors
///
/// Those of [`metres`].
pub fn metres_in(text: &str, unit: f64) -> Result<f64, IndexError> {
    let text = text.trim();
    let named = UNITS
        .iter()
        .flat_map(|(names, metres)| names.iter().map(move |name| (*name, *metres)))
        .filter(|(name, _)| text.ends_with(name))
        .max_by_key(|(name, _)| name.len());
    let (number, unit) = named.map_or((text, unit), |(name, metres)| {
        (&text[..text.len() - name.len()], metres)
    });
    let number = java_number::parse_double(number).ok_or_else(|| java_number::refusal(number))?;
    Ok(number * unit)
}

/// Distances from a place, in a unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Distance {
    pub origin: Point,
    /// Measured on a plane, which is off from some hundred kilometres on.
    pub is_plane: bool,
    /// How many metres the unit has.
    pub unit: f64,
}

impl Distance {
    #[must_use]
    pub fn to(&self, point: &Point) -> f64 {
        let metres = if self.is_plane {
            self.origin.on_plane(point)
        } else {
            self.origin.distance(point)
        };
        metres / self.unit
    }
}

impl Point {
    /// The distance to `other` in metres on a plane, as OpenSearch's `GeoUtils.planeDistance` reckons it.
    fn on_plane(&self, other: &Self) -> f64 {
        let x = (other.lon - self.lon).to_radians()
            * f64::midpoint(other.lat, self.lat).to_radians().cos();
        let y = (other.lat - self.lat).to_radians();
        (x * x + y * y).sqrt() * EARTH_RADIUS
    }
}

#[cfg(test)]
mod tests;
