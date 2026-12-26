//! `GeoJSON` as a document has it.

use serde_json::{Map, Value};

use super::{Geometry, Path, Place, Reading, Surface, coordinates::Coordinates};
use crate::{
    error::{ErrorKind, IndexError},
    geo,
    json_tree::token_of,
};

/// Reads a shape.
///
/// # Errors
///
/// What OpenSearch says caused its refusal, without where in the document it is.
pub(super) fn read(shape: &Map<String, Value>, how: Reading) -> Result<Geometry, IndexError> {
    let text = |name| match shape.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.as_str())),
        Some(other) => Err(misfit(name, other)),
    };
    let kind = text("type")?.ok_or_else(|| IndexError::illegal_argument("Required [type]"))?;
    let coordinates = match shape.get("coordinates") {
        None => None,
        Some(object @ Value::Object(_)) => return Err(misfit("coordinates", object)),
        Some(value) => {
            Some(Coordinates::read(value).map_err(|cause| in_field("coordinates", cause))?)
        }
    };
    let geometries = match shape.get("geometries") {
        None => None,
        Some(Value::Array(items)) => Some(items.iter().map(|item| inner(item, how)).collect()),
        Some(item) => Some(inner(item, how).map(|only| vec![only])),
    }
    .transpose()
    .map_err(|cause| in_field("geometries", cause))?;
    let radius = text("radius")?
        .map(geo::distance::metres)
        .transpose()
        .map_err(|cause| in_field("radius", cause))?;
    let given = Given {
        kind,
        coordinates,
        geometries,
        orientation: text("orientation")?,
        radius,
    };
    given.build(how).map_err(|cause| {
        wrap(
            "Failed to build [geojson] after last required field arrived",
            cause,
        )
    })
}

fn inner(value: &Value, how: Reading) -> Result<Geometry, IndexError> {
    match value {
        Value::Object(shape) => read(shape, how),
        other => Err(plain(format!(
            "[geojson] Expected START_OBJECT but was: {}",
            token_of(other)
        ))),
    }
}

fn plain(reason: impl Into<String>) -> IndexError {
    IndexError::of_kind(ErrorKind::XContentParseException, reason)
}

fn wrap(reason: impl Into<String>, cause: IndexError) -> IndexError {
    plain(reason).with_caused_by(cause)
}

fn in_field(name: &str, cause: IndexError) -> IndexError {
    wrap(format!("[geojson] failed to parse field [{name}]"), cause)
}

fn misfit(name: &str, value: &Value) -> IndexError {
    plain(format!(
        "[geojson] {name} doesn't support values of type: {}",
        token_of(value)
    ))
}

/// What a shape says of itself.
struct Given<'a> {
    kind: &'a str,
    coordinates: Option<Coordinates>,
    geometries: Option<Vec<Geometry>>,
    orientation: Option<&'a str>,
    radius: Option<f64>,
}

impl Given<'_> {
    fn build(self, how: Reading) -> Result<Geometry, IndexError> {
        let right = self.orientation.map(orientation).transpose()?;
        let lower = self.kind.to_lowercase();
        let is_area = matches!(lower.as_str(), "polygon" | "multipolygon");
        if lower == "geometrycollection" {
            let Some(geometries) = &self.geometries else {
                return Err(IndexError::parse("geometries not included"));
            };
            if self.coordinates.is_some() {
                return Err(self.not_for("coordinates"));
            }
            self.refuse(&[
                ("orientation", right.is_some()),
                ("radius", self.radius.is_some()),
            ])?;
            return Ok(Geometry::Collection(some(geometries.clone())?));
        }
        let known = [
            "point",
            "multipoint",
            "linestring",
            "multilinestring",
            "envelope",
            "bbox",
            "circle",
        ];
        if !is_area && !known.contains(&lower.as_str()) {
            return Err(IndexError::illegal_argument(format!(
                "No enum constant org.opensearch.geometry.ShapeType.{}",
                self.kind.to_uppercase()
            )));
        }
        let Some(coordinates) = &self.coordinates else {
            return Err(IndexError::parse("coordinates not included"));
        };
        if lower == "circle" && self.radius.is_none() {
            return Err(IndexError::parse("radius is not specified"));
        }
        self.refuse(&[
            ("geometries", self.geometries.is_some()),
            ("orientation", right.is_some() && !is_area),
            ("radius", self.radius.is_some() && lower != "circle"),
        ])?;
        let how = Reading {
            // The two types of fields have parsers of their own.
            right: right.unwrap_or(how.right || how.on == Surface::Globe),
            ..how
        };
        Ok(match lower.as_str() {
            "point" => Geometry::Point(coordinates.point()?),
            "multipoint" => Geometry::MultiPoint(some(coordinates.each(Coordinates::point)?)?),
            "linestring" => Geometry::Line(coordinates.line()?),
            "multilinestring" => Geometry::MultiLine(some(coordinates.each(Coordinates::line)?)?),
            "polygon" => Geometry::Polygon(coordinates.polygon(how)?),
            "multipolygon" => {
                Geometry::MultiPolygon(some(coordinates.each(|area| area.polygon(how))?)?)
            }
            "circle" => Geometry::Circle {
                centre: coordinates.point()?,
                metres: self.radius.unwrap_or_default(),
            },
            _ => coordinates.envelope()?,
        })
    }

    /// Refuses the first parameter that is given where the type has none.
    fn refuse(&self, params: &[(&str, bool)]) -> Result<(), IndexError> {
        match params.iter().find(|(_, given)| *given) {
            Some((name, _)) => Err(self.not_for(name)),
            None => Ok(()),
        }
    }

    fn not_for(&self, param: &str) -> IndexError {
        IndexError::parse(format!(
            "parameter {param} is not supported for type {}",
            self.kind
        ))
    }
}

/// Whether the outer edges go counterclockwise.
///
/// # Errors
///
/// OpenSearch's for a word that is no orientation.
pub(super) fn orientation(text: &str) -> Result<bool, IndexError> {
    match text.to_lowercase().as_str() {
        "right" | "counterclockwise" | "ccw" => Ok(true),
        "left" | "clockwise" | "cw" => Ok(false),
        _ => Err(IndexError::illegal_argument(format!(
            "Unknown orientation [{text}]"
        ))),
    }
}

fn some<T>(items: Vec<T>) -> Result<Vec<T>, IndexError> {
    if items.is_empty() {
        return Err(IndexError::illegal_argument(
            "the list of shapes cannot be null or empty",
        ));
    }
    Ok(items)
}

fn exception(reason: &str) -> IndexError {
    IndexError::of_kind(ErrorKind::Exception, reason)
}

impl Coordinates {
    fn point(&self) -> Result<Place, IndexError> {
        match self {
            Self::Place(place) => Ok(*place),
            Self::List(_) => Err(exception("expected a single points but got a list")),
        }
    }

    fn each<T>(&self, read: impl Fn(&Self) -> Result<T, IndexError>) -> Result<Vec<T>, IndexError> {
        match self {
            Self::Place(_) => Err(exception("expected a list of points but got a point")),
            Self::List(items) => items.iter().map(read).collect(),
        }
    }

    fn line(&self) -> Result<Path, IndexError> {
        match self {
            Self::List(items) if items.len() < 2 => {
                Err(exception("not enough points to build a line"))
            }
            _ => self.each(Self::point),
        }
    }

    fn polygon(&self, how: Reading) -> Result<Vec<Path>, IndexError> {
        let rings = self.each(|ring| {
            let mut ring = ring.line()?;
            if !how.right {
                ring.reverse();
            }
            closed(&mut ring, how.coerce)?;
            Ok(ring)
        })?;
        if rings.is_empty() {
            return Err(IndexError::illegal_argument(
                "a polygon must have at least one ring",
            ));
        }
        long_enough(&rings)?;
        Ok(rings)
    }

    fn envelope(&self) -> Result<Geometry, IndexError> {
        let corners = self.each(Self::point)?;
        let [first, second] = corners.as_slice() else {
            return Err(IndexError::parse(format!(
                "invalid number of points [{}] provided for geo_shape [ENVELOPE] when expecting an array of 2 coordinates",
                corners.len()
            )));
        };
        envelope(first.x, second.x, first.y, second.y)
    }
}

/// A box whose north is not south of its south.
///
/// # Errors
///
/// OpenSearch's for one that is.
pub(super) fn envelope(
    west: f64,
    east: f64,
    north: f64,
    south: f64,
) -> Result<Geometry, IndexError> {
    if north < south {
        return Err(IndexError::illegal_argument(
            "max y cannot be less than min x",
        ));
    }
    Ok(Geometry::Envelope {
        west,
        east,
        north,
        south,
    })
}

/// Closes `ring` with `coerce`, else refuses an open one.
///
/// # Errors
///
/// OpenSearch's for a ring that stays open.
pub(super) fn closed(ring: &mut Path, coerce: bool) -> Result<(), IndexError> {
    let (Some(first), Some(last)) = (ring.first().copied(), ring.last().copied()) else {
        return Ok(());
    };
    if first.is_at(&last) {
        return Ok(());
    }
    if !coerce {
        let end = ring.len() - 1;
        return Err(IndexError::illegal_argument(format!(
            "first and last points of the linear ring must be the same (it must close itself): x[0]={:?} \
             x[{end}]={:?} y[0]={:?} y[{end}]={:?}",
            first.x, last.x, first.y, last.y
        )));
    }
    ring.push(first);
    Ok(())
}

/// Refuses an edge that encloses nothing.
///
/// # Errors
///
/// OpenSearch's for fewer than four places.
pub(super) fn long_enough(rings: &[Path]) -> Result<(), IndexError> {
    if rings.iter().any(|ring| ring.len() < 4) {
        return Err(IndexError::illegal_argument(
            "at least 4 polygon points required",
        ));
    }
    Ok(())
}
