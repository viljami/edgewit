//! `geo_bounding_box` and `geo_distance` on a `geo_point` field (ADR 0035): each document's points, read from the
//! field's keyword column, tested against the box or the circle.
//! <https://docs.opensearch.org/3.10/query-dsl/geo-and-xy/geo-bounding-box/>
//! <https://docs.opensearch.org/3.10/query-dsl/geo-and-xy/geodistance/>

use std::cmp::Ordering;

use serde_json::Value;

use super::{
    full_text::{flag, text},
    given,
    query::{Query, boost, object},
    refused::{Refused, Why},
    shape_query::Validation,
};
use crate::{
    aggs::render::java_double,
    error::IndexError,
    geo::{
        self, Point, Shape,
        bounds::{Bounds, CORNERS, Sides},
        cell::Grid,
        distance::Distance,
    },
    json_tree::{Field, Kind, Node},
};

/// The parameters both queries take besides the field.
#[derive(Default)]
struct Common {
    boost: Option<f32>,
    validation: Validation,
    ignore_unmapped: bool,
}

impl Common {
    /// Reads `param` of `query`; `false` for one that it does not know.
    fn read(&mut self, query: &str, param: &Field) -> Result<bool, IndexError> {
        match param.name.as_str() {
            "boost" => self.boost = Some(boost(query, &param.value)?),
            "validation_method" => self.validation = validated(&param.value)?,
            "ignore_unmapped" => self.ignore_unmapped = flag(&param.value)?,
            "_name" => {}
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The query on `field` for `shape`, which has its corners or its centre at `degrees`.
    fn query(self, name: &str, field: &str, shape: Shape, degrees: &[Degree]) -> Query {
        let mut outside = degrees.iter().filter(|degree| !degree.is_on_map());
        let field = field.to_owned();
        let Some(first) = outside.clone().min_by_key(|degree| degree.turn()) else {
            return Query::Geo {
                field,
                shape,
                ignore_unmapped: self.ignore_unmapped,
                boost: self.boost.unwrap_or(1.0),
            };
        };
        let why = if self.validation == Validation::IgnoreMalformed {
            Why::Argument(first.refusal())
        } else {
            let faults = outside.by_ref().map(|degree| {
                let Degree {
                    of,
                    name: axis,
                    value,
                } = degree;
                format!("[{name}] {of} {axis} is invalid: {}", java_double(*value))
            });
            Why::Places(faults.collect())
        };
        Query::Refused(Refused {
            field: Some(field),
            why,
        })
    }
}

/// A latitude or a longitude in a query.
struct Degree {
    /// What of the shape it is.
    of: &'static str,
    name: &'static str,
    value: f64,
}

impl Degree {
    const fn latitude(of: &'static str, value: f64) -> Self {
        let name = "latitude";
        Self { of, name, value }
    }

    const fn longitude(of: &'static str, value: f64) -> Self {
        let name = "longitude";
        Self { of, name, value }
    }

    fn most(&self) -> f64 {
        if self.name == "latitude" { 90.0 } else { 180.0 }
    }

    /// When Lucene looks at it: at the lower left corner of a box first.
    fn turn(&self) -> Option<usize> {
        let turns = ["bottom", "left", "top", "right"];
        turns.iter().position(|of| *of == self.of)
    }

    fn is_on_map(&self) -> bool {
        self.value.abs() <= self.most()
    }

    /// What OpenSearch says of it when it goes to the shape unchecked.
    fn refusal(&self) -> String {
        let (name, most) = (self.name, java_double(self.most()));
        let value = java_double(self.value);
        format!("invalid {name} {value}; must be between -{most} and {most}")
    }
}

/// How to take places that are out of range.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a name that is none.
pub(super) fn validated(value: &Node) -> Result<Validation, IndexError> {
    let given = text(value);
    match given.to_uppercase().as_str() {
        "STRICT" => Ok(Validation::Strict),
        "IGNORE_MALFORMED" => Ok(Validation::IgnoreMalformed),
        "COERCE" => Ok(Validation::Coerce),
        _ => Err(IndexError::illegal_argument(format!(
            "operator needs to be either [COERCE, IGNORE_MALFORMED, STRICT], but not [{given}]"
        ))),
    }
}

/// `bounds` with its corners brought into range, as `coerce` asks. A box as wide as the world stays so.
fn coerced(bounds: &Bounds) -> Bounds {
    let width = bounds.right - bounds.left;
    let is_whole = width > 0.0 && width.rem_euclid(360.0) == 0.0;
    let corner = |lat, lon| Point { lat, lon }.wrapped();
    let top = corner(bounds.top, bounds.left);
    let bottom = corner(bounds.bottom, bounds.right);
    Bounds {
        top: top.lat,
        left: if is_whole { -180.0 } else { top.lon },
        bottom: bottom.lat,
        right: if is_whole { 180.0 } else { bottom.lon },
    }
}

/// Parses `geo_bounding_box`: corners as `top_left` and `bottom_right` (or `top_right` and `bottom_left`), or as
/// `top`, `left`, `bottom` and `right`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for a missing field, an unknown parameter or a bad corner.
pub fn bounding_box(body: &Node) -> Result<Query, IndexError> {
    const NAME: &str = "geo_bounding_box";
    let (mut field, mut common) = (None, Common::default());
    for param in object(NAME, body)? {
        match param.name.as_str() {
            "type" => executed(&param.value)?,
            _ if common.read(NAME, param)? => {}
            _ if field.is_none() => field = Some(param),
            _ => return Err(unexpected(NAME, param)),
        }
    }
    let field = field.ok_or_else(|| {
        IndexError::parsing(
            format!("failed to parse [{NAME}] query. field name expected"),
            body.pos,
        )
    })?;
    let corners = field.value.fields().ok_or_else(|| malformed(NAME, field))?;
    let mut sides = Sides::default();
    for corner in corners {
        if let Some(side) = sides.side(&corner.name) {
            *side = Some(coordinate(NAME, corner)?);
        } else if CORNERS.contains(&corner.name.as_str()) {
            let place = point(NAME, corner)?;
            sides.corner(&corner.name, &corner.value.to_value(), place);
        } else {
            return Err(IndexError::parse(format!(
                "failed to parse [{NAME}] query. [failed to parse bounding box. unexpected field [{}]]",
                corner.name
            )));
        }
    }
    let bounds = sides.bounds().ok_or_else(|| {
        IndexError::parsing(
            format!("failed to parse [{NAME}] query. could not find all four corners"),
            field.value.pos,
        )
    })?;
    if let Some(reason) = empty_box(bounds.top, bounds.left, bounds.bottom, bounds.right) {
        return Err(IndexError::illegal_argument(reason));
    }
    let bounds = match common.validation {
        Validation::Coerce => coerced(&bounds),
        _ => bounds,
    };
    let degrees = [
        Degree::latitude("top", bounds.top),
        Degree::longitude("left", bounds.left),
        Degree::latitude("bottom", bounds.bottom),
        Degree::longitude("right", bounds.right),
    ];
    Ok(common.query(NAME, &field.name, Shape::Box(bounds), &degrees))
}

/// Checks the `type` of a box, how it is to be run, which changes nothing.
fn executed(value: &Node) -> Result<(), IndexError> {
    let given = text(value);
    if ["memory", "indexed"].contains(&given.as_str()) {
        return Ok(());
    }
    let why = format!("no type can be parsed from ordinal {given}");
    Err(IndexError::illegal_argument(why))
}

/// Why the box has no inside, in OpenSearch's words.
fn empty_box(top: f64, left: f64, bottom: f64, right: f64) -> Option<String> {
    let texts = |one, other, between| [java_double(one), java_double(other)].join(between);
    match top.partial_cmp(&bottom) {
        Some(Ordering::Equal) => {
            let sides = texts(top, bottom, " == ");
            return Some(format!("top cannot be the same as bottom: {sides}"));
        }
        Some(Ordering::Less) => {
            let sides = texts(top, bottom, " vs. ");
            return Some(format!("top is below bottom corner: {sides}"));
        }
        _ => {}
    }
    (left.partial_cmp(&right) == Some(Ordering::Equal)).then(|| {
        let sides = texts(left, right, " == ");
        format!("left cannot be the same as right: {sides}")
    })
}

/// Parses `geo_distance`: a `distance` and the field's centre point.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for a missing field or distance, an unknown parameter or a bad point.
pub fn distance(body: &Node) -> Result<Query, IndexError> {
    const NAME: &str = "geo_distance";
    let (mut field, mut common) = (None, Common::default());
    let (mut metres, mut unit) = (None, 1.0);
    let mut halves = Halves::default();
    for param in object(NAME, body)? {
        match param.name.as_str() {
            "distance" => {
                let text = match &param.value.kind {
                    Kind::String(text) => text.clone(),
                    Kind::Number(number) => number.to_string(),
                    _ => return Err(malformed(NAME, param)),
                };
                if text.is_empty() {
                    let why = "distance must not be null or empty";
                    return Err(IndexError::illegal_argument(why));
                }
                metres = Some(text);
            }
            "unit" => {
                let name = param.value.as_text();
                unit = geo::distance::unit(&name).ok_or_else(|| {
                    IndexError::illegal_argument(format!("No distance unit match [{name}]"))
                })?;
            }
            "distance_type" => measured(&param.value)?,
            _ if common.read(NAME, param)? || halves.read(param)? => {}
            _ if field.is_none() && halves.field.is_none() => field = Some(param),
            _ => return Err(unexpected(NAME, param)),
        }
    }
    let (field, middle) = match (field, halves.field) {
        (Some(field), _) => (field.name.as_str(), centre(field)),
        (None, Some(name)) => (name, Ok(halves.point)),
        (None, None) => {
            let why = format!("failed to parse [{NAME}] query. field name expected");
            return Err(IndexError::parsing(why, body.pos));
        }
    };
    let metres = metres.ok_or_else(|| {
        IndexError::parsing("geo_distance requires 'distance' to be specified", body.end)
    })?;
    let metres = geo::distance::metres_in(&metres, unit)?;
    if metres <= 0.0 {
        let why = "distance must be greater than zero";
        return Err(IndexError::illegal_argument(why));
    }
    if metres.is_nan() {
        return Ok(Query::Refused(Refused {
            field: Some(field.to_owned()),
            why: Why::Argument("radiusMeters: 'NaN' is invalid".to_owned()),
        }));
    }
    let centre = match common.validation {
        Validation::Coerce => middle?.wrapped(),
        _ => middle?,
    };
    let degrees = [
        Degree::latitude("center point", centre.lat),
        Degree::longitude("center point", centre.lon),
    ];
    let circle = Shape::Circle { centre, metres };
    Ok(common.query(NAME, field, circle, &degrees))
}

/// A centre given as `field.lat` and `field.lon`. A half that is not given is no place on the map.
struct Halves<'a> {
    field: Option<&'a str>,
    point: Point,
}

impl Default for Halves<'_> {
    fn default() -> Self {
        let (lat, lon) = (f64::NAN, f64::NAN);
        Self {
            field: None,
            point: Point { lat, lon },
        }
    }
}

impl<'a> Halves<'a> {
    /// Takes `param` when it is one of the two.
    fn read(&mut self, param: &'a Field) -> Result<bool, IndexError> {
        if matches!(param.value.kind, Kind::Object(_) | Kind::Array(_)) {
            return Ok(false);
        }
        let (field, half) = if let Some(field) = param.name.strip_suffix(".lat") {
            (field, &mut self.point.lat)
        } else if let Some(field) = param.name.strip_suffix(".lon") {
            (field, &mut self.point.lon)
        } else {
            return Ok(false);
        };
        if param.value.kind != Kind::Null {
            *half = given::double(&param.value)?;
        }
        self.field = Some(field);
        Ok(true)
    }
}

/// Checks the `distance_type` of a circle, which changes nothing: Lucene measures along an arc.
fn measured(value: &Node) -> Result<(), IndexError> {
    let given = text(value).to_lowercase();
    if ["plane", "arc"].contains(&given.as_str()) {
        return Ok(());
    }
    let why = format!("No geo distance for [{given}]");
    Err(IndexError::illegal_argument(why))
}

/// Parses `_geo_bucket`, a query of Edgewit's own: the documents in one bucket of a `geo_distance`, `geohash_grid` or
/// `geotile_grid` aggregation, for the `top_hits` inside it, which may run on another node.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown query when it is not as [`crate::aggs`] writes it.
pub fn bucket(body: &Node) -> Result<Query, IndexError> {
    let value = body.to_value();
    let shape = ring(&value["ring"]).or_else(|| cell(&value["cell"]));
    let (Some(field), Some(shape)) = (value["field"].as_str(), shape) else {
        return Err(IndexError::parsing("unknown query [_geo_bucket]", body.pos));
    };
    Ok(Query::Geo {
        field: field.to_owned(),
        shape,
        ignore_unmapped: true,
        boost: 1.0,
    })
}

fn ring(value: &Value) -> Option<Shape> {
    let number = |name: &str| value[name].as_f64();
    Some(Shape::Ring {
        distance: Distance {
            origin: geo::parse_any(&value["origin"]).ok()?,
            is_plane: value["is_plane"].as_bool()?,
            unit: number("unit")?,
        },
        from: number("from")?,
        to: number("to").unwrap_or(f64::INFINITY),
    })
}

fn cell(value: &Value) -> Option<Shape> {
    let grid = match value["grid"].as_str()? {
        "geohash_grid" => Grid::Geohash,
        "geohex_grid" => Grid::Hexagon,
        _ => Grid::Tile,
    };
    let (precision, cell) = grid.named(value["key"].as_str()?)?;
    let bounds = value["bounds"].as_object().and_then(|given| {
        let mut sides = Sides::default();
        for (name, degrees) in given {
            *sides.side(name)? = degrees.as_f64();
        }
        sides.bounds()
    });
    Some(Shape::Cell {
        bounds,
        grid,
        precision,
        cell,
    })
}

/// The centre of a `geo_distance`, whose errors OpenSearch does not wrap.
fn centre(field: &Field) -> Result<Point, IndexError> {
    let value = match &field.value.kind {
        Kind::Number(geohash) => Value::String(geohash.to_string()),
        _ => field.value.to_value(),
    };
    if value.as_array().is_some_and(|items| items.len() < 2) {
        let why = "[geo_point] field type should have at least two dimensions";
        return Err(IndexError::parse(why));
    }
    let texts = ["lat", "lon"].map(|name| value[name].as_str());
    if let Some(text) = texts
        .into_iter()
        .flatten()
        .find(|text| text.parse::<f64>().is_err())
    {
        return Err(IndexError::number_format(text));
    }
    geo::parse_any(&value).map_err(|refusal| match refusal {
        geo::Refusal::Malformed(why) if why.starts_with("unsupported symbol") => {
            IndexError::parse(why.clone()).with_caused_by(IndexError::illegal_argument(why))
        }
        geo::Refusal::Malformed(why) | geo::Refusal::OutOfRange(why) => IndexError::parse(why),
    })
}

fn point(query: &str, field: &Field) -> Result<Point, IndexError> {
    geo::parse_any(&field.value.to_value()).map_err(|refusal| {
        let cause = match refusal {
            geo::Refusal::Malformed(cause) | geo::Refusal::OutOfRange(cause) => cause,
        };
        IndexError::parsing(
            format!("failed to parse [{query}] query. {cause}"),
            field.value.pos,
        )
    })
}

fn coordinate(query: &str, field: &Field) -> Result<f64, IndexError> {
    match field.value.to_value() {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
    .ok_or_else(|| malformed(query, field))
}

fn malformed(query: &str, field: &Field) -> IndexError {
    IndexError::parsing(
        format!(
            "failed to parse [{query}] query. could not parse [{}]",
            field.name
        ),
        field.value.pos,
    )
}

fn unexpected(query: &str, field: &Field) -> IndexError {
    IndexError::parsing(
        format!(
            "failed to parse [{query}] query. unexpected field [{}]",
            field.name
        ),
        field.value.pos,
    )
}
