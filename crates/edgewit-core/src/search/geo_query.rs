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
    geo::{self, Point, Shape},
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
    let (mut top, mut left, mut bottom, mut right) = (None, None, None, None);
    for corner in corners {
        let point = || point(NAME, corner);
        match corner.name.as_str() {
            "top_left" => (top, left) = point().map(|p| (Some(p.lat), Some(p.lon)))?,
            "bottom_right" => (bottom, right) = point().map(|p| (Some(p.lat), Some(p.lon)))?,
            "top_right" => (top, right) = point().map(|p| (Some(p.lat), Some(p.lon)))?,
            "bottom_left" => (bottom, left) = point().map(|p| (Some(p.lat), Some(p.lon)))?,
            "top" => top = Some(coordinate(NAME, corner)?),
            "left" => left = Some(coordinate(NAME, corner)?),
            "bottom" => bottom = Some(coordinate(NAME, corner)?),
            "right" => right = Some(coordinate(NAME, corner)?),
            _ => return Err(unexpected(NAME, corner)),
        }
    }
    let (Some(top), Some(left), Some(bottom), Some(right)) = (top, left, bottom, right) else {
        return Err(IndexError::parsing(
            format!("failed to parse [{NAME}] query. could not find all four corners"),
            field.value.pos,
        ));
    };
    if let Some(reason) = empty_box(top, left, bottom, right) {
        return Err(IndexError::illegal_argument(reason));
    }
    Ok(Query::Geo {
        field: field.name.clone(),
        shape: Shape::Box {
            top,
            left,
            bottom,
            right,
        },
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
    let (mut field, mut weight, mut metres) = (None, 1.0, None);
    for param in object(NAME, body)? {
        match param.name.as_str() {
            "boost" => weight = boost(NAME, &param.value)?,
            "distance" => {
                let text = match &param.value.kind {
                    Kind::String(text) => text.clone(),
                    Kind::Number(number) => number.to_string(),
                    _ => return Err(malformed(NAME, param)),
                };
                metres = Some(geo::metres(&text).ok_or_else(|| malformed(NAME, param))?);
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
    let metres = metres.ok_or_else(|| IndexError::illegal_argument("distance must not be null"))?;
    Ok(Query::Geo {
        field: field.name.clone(),
        shape: Shape::Circle {
            centre: point(NAME, field)?,
            metres,
        },
        boost: weight,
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
