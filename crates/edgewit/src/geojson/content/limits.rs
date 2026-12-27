//! How much one shape of an upload may have.

use std::collections::VecDeque;

use serde_json::Value;

use super::Object;
use crate::{cluster_settings::Store, error::OpenSearchError, geojson::settings};

/// The limits in effect.
#[derive(Debug, Clone, Copy)]
pub(in crate::geojson) struct Limits {
    pub points: i64,
    pub holes: i64,
    pub shapes: i64,
    pub depth: i64,
}

fn refused(what: &str, limit: i64) -> OpenSearchError {
    OpenSearchError::illegal_argument(format!("{what}, exceeds limit of {limit}"))
}

fn count<T>(list: &[T]) -> i64 {
    i64::try_from(list.len()).unwrap_or(i64::MAX)
}

fn lists(values: &[Value]) -> impl Iterator<Item = &Vec<Value>> {
    values.iter().filter_map(Value::as_array)
}

impl Limits {
    pub fn of(settings: &Store) -> Self {
        // Every value that the settings keep is a number.
        let value = |name| settings.value(name).parse().unwrap_or(i64::MAX);
        Self {
            points: value(settings::POINTS),
            holes: value(settings::HOLES),
            shapes: value(settings::SHAPES),
            depth: value(settings::DEPTH),
        }
    }

    /// Refuses a `geometry` that has more. What is no shape is left to the field.
    pub fn check(self, geometry: &Object) -> Result<(), OpenSearchError> {
        let mut waiting = VecDeque::from([(geometry, 0)]);
        while let Some((geometry, depth)) = waiting.pop_front() {
            if depth > self.depth {
                return Err(OpenSearchError::illegal_argument(format!(
                    "GeometryCollection nesting depth {depth} exceeds limit of {}",
                    self.depth
                )));
            }
            let Some(kind) = super::text(geometry, "type")? else {
                continue;
            };
            if kind == "GeometryCollection" {
                let Some(Value::Array(inner)) = geometry.get("geometries") else {
                    continue;
                };
                self.many(&kind, "geometries", inner)?;
                let inner = inner.iter().filter_map(Value::as_object);
                waiting.extend(inner.map(|geometry| (geometry, depth + 1)));
                continue;
            }
            let Some(Value::Array(coordinates)) = geometry.get("coordinates") else {
                continue;
            };
            match kind.as_str() {
                "LineString" => self.line(coordinates)?,
                "Polygon" => self.polygon(coordinates)?,
                "MultiLineString" => {
                    self.many(&kind, "LineStrings", coordinates)?;
                    lists(coordinates).try_for_each(|line| self.line(line))?;
                }
                "MultiPolygon" => {
                    self.many(&kind, "Polygons", coordinates)?;
                    lists(coordinates).try_for_each(|rings| self.polygon(rings))?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn many(self, kind: &str, of: &str, shapes: &[Value]) -> Result<(), OpenSearchError> {
        let shapes = count(shapes);
        if shapes > self.shapes {
            return Err(refused(&format!("{kind} has {shapes} {of}"), self.shapes));
        }
        Ok(())
    }

    fn line(self, points: &[Value]) -> Result<(), OpenSearchError> {
        self.points("LineString", points)
    }

    fn points(self, what: &str, points: &[Value]) -> Result<(), OpenSearchError> {
        let points = count(points);
        if points > self.points {
            let what = format!("{what} has {points} coordinates");
            return Err(refused(&what, self.points));
        }
        Ok(())
    }

    fn polygon(self, rings: &[Value]) -> Result<(), OpenSearchError> {
        let holes = count(rings) - 1;
        if holes > self.holes {
            return Err(refused(&format!("Polygon has {holes} holes"), self.holes));
        }
        for (position, ring) in rings.iter().enumerate() {
            let Some(ring) = ring.as_array() else {
                continue;
            };
            if position == 0 {
                self.points("Polygon outer ring", ring)?;
            } else {
                self.points(&format!("Polygon hole {position}"), ring)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
