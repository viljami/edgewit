//! Boxes on the map, and the corners and sides that a request gives of one.

use serde_json::Value;

use super::{Point, hash::far_corner};

/// A box, edges included; it crosses the antimeridian when `left` is east of `right`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub top: f64,
    pub left: f64,
    pub bottom: f64,
    pub right: f64,
}

impl Bounds {
    #[must_use]
    pub fn contains(&self, point: &Point) -> bool {
        let lon = if self.left <= self.right {
            (self.left..=self.right).contains(&point.lon)
        } else {
            point.lon >= self.left || point.lon <= self.right
        };
        (self.bottom..=self.top).contains(&point.lat) && lon
    }
}

/// The names of the corners in a request.
pub const CORNERS: [&str; 4] = ["top_left", "bottom_right", "top_right", "bottom_left"];

/// What a request has said of a box so far.
#[derive(Debug, Default)]
pub struct Sides {
    pub top: Option<f64>,
    pub left: Option<f64>,
    pub bottom: Option<f64>,
    pub right: Option<f64>,
}

impl Sides {
    /// Takes the corner called `name`, given as `value`, which is at `point`. A geohash stands for that corner of its
    /// cell.
    pub fn corner(&mut self, name: &str, value: &Value, point: Point) {
        let far = far_corner(value).unwrap_or(point);
        let (north, south) = (Some(far.lat), Some(point.lat));
        let (east, west) = (Some(far.lon), Some(point.lon));
        match name {
            "top_left" => (self.top, self.left) = (north, west),
            "bottom_right" => (self.bottom, self.right) = (south, east),
            "top_right" => (self.top, self.right) = (north, east),
            "bottom_left" => (self.bottom, self.left) = (south, west),
            _ => {}
        }
    }

    /// The side called `name`.
    pub fn side(&mut self, name: &str) -> Option<&mut Option<f64>> {
        Some(match name {
            "top" => &mut self.top,
            "left" => &mut self.left,
            "bottom" => &mut self.bottom,
            "right" => &mut self.right,
            _ => return None,
        })
    }

    /// The box, once all its sides are known.
    #[must_use]
    pub fn bounds(&self) -> Option<Bounds> {
        Some(Bounds {
            top: self.top?,
            left: self.left?,
            bottom: self.bottom?,
            right: self.right?,
        })
    }
}

#[cfg(test)]
mod tests;
