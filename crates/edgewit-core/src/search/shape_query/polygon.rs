//! `geo_polygon`: the points inside a polygon. Its sides never cross the antimeridian.

use std::sync::Arc;

use super::{ShapeQuery, Validation, Wanted, failed};
use crate::{
    error::IndexError,
    geo::{
        self, Point, Refusal,
        shape::{area::Area, query::ring_of},
    },
    json_tree::{Field, Kind, Node},
    search::{
        compile::{Context, shard_error, text},
        full_text::flag,
        query::{Query, boost, object, unsupported},
    },
};

const NAME: &str = "geo_polygon";

/// Parses `geo_polygon`: a field with the `points` of the polygon, which is closed when it is not.
///
/// # Errors
///
/// OpenSearch's for a missing field, too few points or a bad one, and an unknown parameter.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let (mut field, mut weight, mut ignore_unmapped) = (String::new(), 1.0, false);
    let mut validation = Validation::default();
    let mut points = None;
    for param in object(NAME, body)? {
        match (param.name.as_str(), &param.value.kind) {
            (_, Kind::Object(params)) => {
                param.name.clone_into(&mut field);
                points = Some(corners(params)?);
            }
            (_, Kind::Array(_)) => {
                return Err(IndexError::parsing(
                    format!("[{NAME}] unexpected token type [START_ARRAY]"),
                    param.value.pos,
                ));
            }
            ("boost", _) => weight = boost(NAME, &param.value)?,
            ("ignore_unmapped", _) => ignore_unmapped = flag(&param.value)?,
            ("validation_method", _) => validation = validated(&param.value)?,
            ("_name", _) => {}
            _ => return Err(unsupported(NAME, param)),
        }
    }
    let Some(mut points) = points else {
        return Err(IndexError::illegal_argument("fieldName must not be null"));
    };
    if points.is_empty() {
        return Err(IndexError::illegal_argument(
            "polygon must not be null or empty",
        ));
    }
    let is_closed = points.first() == points.last();
    if points.len() < if is_closed { 4 } else { 3 } {
        return Err(IndexError::illegal_argument(
            "too few points defined for geo_polygon query",
        ));
    }
    if is_closed {
        points.pop();
    }
    Ok(Query::Shape(ShapeQuery {
        field,
        wanted: Wanted::Corners(Arc::new(points), validation),
        boost: weight,
        ignore_unmapped,
    }))
}

fn validated(value: &Node) -> Result<Validation, IndexError> {
    let given = text(&value.to_value());
    match given.to_uppercase().as_str() {
        "STRICT" => Ok(Validation::Strict),
        "IGNORE_MALFORMED" => Ok(Validation::IgnoreMalformed),
        "COERCE" => Ok(Validation::Coerce),
        _ => Err(IndexError::illegal_argument(format!(
            "operator needs to be either [COERCE, IGNORE_MALFORMED, STRICT], but not [{given}]"
        ))),
    }
}

fn corners(params: &[Field]) -> Result<Vec<Point>, IndexError> {
    let mut points = Vec::new();
    for param in params {
        match (param.name.as_str(), &param.value.kind) {
            ("points", Kind::Array(items)) => {
                for item in items {
                    points.push(geo::parse_any(&item.to_value()).map_err(
                        |refusal| match refusal {
                            Refusal::Malformed(why) | Refusal::OutOfRange(why) => {
                                IndexError::parse(why)
                            }
                        },
                    )?);
                }
            }
            (_, Kind::Array(_)) => return Err(unsupported(NAME, param)),
            (name, _) => {
                return Err(IndexError::parsing(
                    format!(
                        "[{NAME}] query does not support token type [{}] under [{name}]",
                        param.value.token()
                    ),
                    param.value.pos,
                ));
            }
        }
    }
    Ok(points)
}

/// The area inside `corners`.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a corner that is out of range.
pub(super) fn area(
    ctx: &Context<'_>,
    corners: &[Point],
    validation: Validation,
) -> Result<Area, IndexError> {
    let mut ring = Vec::with_capacity(corners.len());
    for point in corners {
        let point = match validation {
            Validation::Coerce => point.wrapped(),
            _ => *point,
        };
        if validation == Validation::Strict
            && let Err(Refusal::OutOfRange(why)) = geo::checked(point, &format!("[{NAME}]"))
        {
            return Err(shard_error(ctx, why));
        }
        geo::shape::in_range(point.lon, point.lat).map_err(|cause| failed(ctx, cause))?;
        ring.push([point.lon, point.lat]);
    }
    Ok(Area::Polygon(ring_of(&ring), Vec::new()))
}
