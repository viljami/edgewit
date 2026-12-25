//! `geo_bounding_box` and `geo_distance` on a `geo_point` field (ADR 0035): each document's points, read from the
//! field's keyword column, tested against the box or the circle.
//! <https://docs.opensearch.org/3.10/query-dsl/geo-and-xy/geo-bounding-box/>
//! <https://docs.opensearch.org/3.10/query-dsl/geo-and-xy/geodistance/>

use std::cmp::Ordering;

use serde_json::Value;

use super::query::{Query, boost, object};
use crate::{
    aggs::render::java_double,
    error::IndexError,
    geo::{
        self, Point, Shape,
        bounds::{CORNERS, Sides},
        cell::Grid,
        distance::Distance,
    },
    json_tree::{Field, Kind, Node},
};

/// The parameters both queries take besides the field.
const COMMON: &[&str] = &["boost", "_name", "validation_method", "ignore_unmapped"];

/// Parses `geo_bounding_box`: corners as `top_left` and `bottom_right` (or `top_right` and `bottom_left`), or as
/// `top`, `left`, `bottom` and `right`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for a missing field, an unknown parameter or a bad corner.
pub fn bounding_box(body: &Node) -> Result<Query, IndexError> {
    const NAME: &str = "geo_bounding_box";
    let (mut field, mut weight) = (None, 1.0);
    for param in object(NAME, body)? {
        match param.name.as_str() {
            "boost" => weight = boost(NAME, &param.value)?,
            "type" => {}
            name if COMMON.contains(&name) => {}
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
    Ok(Query::Geo {
        field: field.name.clone(),
        shape: Shape::Box(bounds),
        boost: weight,
    })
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
    let (mut field, mut weight, mut metres, mut unit) = (None, 1.0, None, 1.0);
    for param in object(NAME, body)? {
        match param.name.as_str() {
            "boost" => weight = boost(NAME, &param.value)?,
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
            "distance_type" => {}
            name if COMMON.contains(&name) => {}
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
    let metres = metres.ok_or_else(|| {
        IndexError::parsing("geo_distance requires 'distance' to be specified", body.end)
    })?;
    let metres = geo::distance::metres_in(&metres, unit)?;
    Ok(Query::Geo {
        field: field.name.clone(),
        shape: Shape::Circle {
            centre: centre(field)?,
            metres,
        },
        boost: weight,
    })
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
    let value = field.value.to_value();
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
    geo::parse(&value, &field.name).map_err(|refusal| match refusal {
        geo::Refusal::Malformed(why) if why.starts_with("unsupported symbol") => {
            IndexError::parse(why.clone()).with_caused_by(IndexError::illegal_argument(why))
        }
        geo::Refusal::Malformed(why) => IndexError::parse(why),
        geo::Refusal::OutOfRange(why) => IndexError::parsing(
            format!("failed to parse [geo_distance] query. {why}"),
            field.value.pos,
        ),
    })
}

fn point(query: &str, field: &Field) -> Result<Point, IndexError> {
    geo::parse(&field.value.to_value(), &field.name).map_err(|refusal| {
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
