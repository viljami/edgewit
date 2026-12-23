//! How far places are from one, for the `geo_distance` aggregation.

use super::{EARTH_RADIUS, Point};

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
