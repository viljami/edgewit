//! `geo_bounds` and `geo_centroid`: the box around the points of a bucket, and their mean.
//! <https://docs.opensearch.org/3.10/aggregations/metric/geobounds/>
//! <https://docs.opensearch.org/3.10/aggregations/metric/geocentroid/>

use serde_json::{Map, Value, json};

use super::{
    body::{flag, only},
    kahan::Kahan,
    render::number,
    request::AggKind,
    values::{Val, to_f64},
};
use crate::{
    error::IndexError,
    geo::{Point, shape::pieces},
    json_tree::Field,
};

/// `geo_bounds` or `geo_centroid`, called `name`, with the parameters `fields` besides its field; `None` for another.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown or malformed parameter.
pub(super) fn parse(name: &str, fields: &[&Field]) -> Result<Option<AggKind>, IndexError> {
    match name {
        "geo_centroid" => {
            only(name, fields, &[])?;
            Ok(Some(AggKind::GeoCentroid))
        }
        "geo_bounds" => {
            only(name, fields, &["wrap_longitude"])?;
            let wraps = fields.last().map_or(Ok(true), |field| flag(name, field))?;
            Ok(Some(AggKind::GeoBounds { wraps }))
        }
        _ => Ok(None),
    }
}

/// What the points seen so far come to.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Points {
    count: u64,
    lat: Kahan,
    lon: Kahan,
    south: f64,
    north: f64,
    /// The least and the greatest longitude from 0 on, and below it: the box may cross the 180th meridian.
    east: (f64, f64),
    west: (f64, f64),
}

impl Default for Points {
    fn default() -> Self {
        let none = (f64::INFINITY, f64::NEG_INFINITY);
        Self {
            count: 0,
            lat: Kahan::default(),
            lon: Kahan::default(),
            south: none.0,
            north: none.1,
            east: none,
            west: none,
        }
    }
}

/// The corners of a box, in degrees.
struct Bounds {
    top: f64,
    left: f64,
    bottom: f64,
    right: f64,
}

impl Points {
    pub fn add(&mut self, point: &Point) {
        self.count += 1;
        self.lat.add(point.lat);
        self.lon.add(point.lon);
        self.south = self.south.min(point.lat);
        self.north = self.north.max(point.lat);
        let side = if point.lon < 0.0 {
            &mut self.west
        } else {
            &mut self.east
        };
        *side = (side.0.min(point.lon), side.1.max(point.lon));
    }

    /// Adds `value`, a point, or the pieces of a shape: two corners of the box around it.
    pub fn see(&mut self, value: &Val) {
        match value {
            Val::Point(point) => self.add(point),
            Val::Text(code) => {
                let pieces = pieces::decode(code);
                let Some([west, east, south, north]) = pieces::around(&pieces) else {
                    return;
                };
                for corner in [[west, south], [east, north]] {
                    let [lon, lat] = pieces::degrees(corner);
                    self.add(&Point { lat, lon });
                }
            }
            _ => {}
        }
    }

    /// Adds a shard's points: their mean times their number, as OpenSearch's reduce does.
    pub fn merge(&mut self, other: &Self) {
        if other.count > 0 {
            let n = count(other.count);
            self.lat.value += n * (other.lat.value / n);
            self.lon.value += n * (other.lon.value / n);
        }
        self.count += other.count;
        self.south = self.south.min(other.south);
        self.north = self.north.max(other.north);
        for (side, more) in [(&mut self.east, other.east), (&mut self.west, other.west)] {
            *side = (side.0.min(more.0), side.1.max(more.1));
        }
    }

    fn bounds(&self, wraps: bool) -> Option<Bounds> {
        let (east, west) = (self.east, self.west);
        let (left, right) = if self.count == 0 {
            return None;
        } else if east.0.is_infinite() {
            west
        } else if west.0.is_infinite() {
            east
        } else if wraps && east.1 - west.0 > (180.0 - east.0) - (-180.0 - west.1) {
            (east.0, west.1)
        } else {
            (west.0, east.1)
        };
        Some(Bounds {
            top: self.north,
            left,
            bottom: self.south,
            right,
        })
    }

    /// The result of `geo_bounds`: empty without points.
    #[must_use]
    pub fn shown_bounds(&self, wraps: bool) -> Value {
        let corner = |lat: f64, lon: f64| json!({"lat": number(lat), "lon": number(lon)});
        match self.bounds(wraps) {
            Some(bounds) => json!({"bounds": {
                "top_left": corner(bounds.top, bounds.left),
                "bottom_right": corner(bounds.bottom, bounds.right),
            }}),
            None => json!({}),
        }
    }

    /// The result of `geo_centroid`: only the count without points.
    #[must_use]
    pub fn shown_centroid(&self) -> Value {
        let mut out = Map::new();
        out.insert("count".into(), self.count.into());
        if self.count > 0 {
            let mean = |sum: Kahan| number(sum.value / count(self.count));
            let location = json!({"lat": mean(self.lat), "lon": mean(self.lon)});
            out.insert("location".into(), location);
        }
        Value::Object(out)
    }
}

/// The number that a `buckets_path` calls `key` in `result`, one of the two shown above: `NaN` when it has no points,
/// `None` for another key.
pub(super) fn value(result: &Value, key: &str) -> Option<f64> {
    let place = match key {
        "top" => "/bounds/top_left/lat",
        "left" => "/bounds/top_left/lon",
        "bottom" => "/bounds/bottom_right/lat",
        "right" => "/bounds/bottom_right/lon",
        "lat" => "/location/lat",
        "lon" => "/location/lon",
        "count" => "/count",
        _ => return None,
    };
    let is_bounds = place.starts_with("/bounds");
    if is_bounds == result.get("count").is_some() {
        return None;
    }
    let number = result.pointer(place).and_then(Value::as_f64);
    Some(number.unwrap_or(f64::NAN))
}

fn count(n: u64) -> f64 {
    to_f64(i64::try_from(n).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests;
