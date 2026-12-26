//! Reads a `geo_shape` and an `xy_shape` query.

use std::sync::Arc;

use super::{ShapeQuery, Wanted, indexed};
use crate::{
    error::IndexError,
    geo::shape::{self, Surface, query::Relation},
    json_tree::{Field, Kind, Node},
    search::{
        compile::text,
        full_text::flag,
        query::{Query, boost, object},
    },
};

fn refused(param: &Field) -> IndexError {
    IndexError::parsing(
        format!("query does not support [{}]", param.name),
        param.value.pos,
    )
}

/// Parses `geo_shape`: a field with a `shape`, or with the place of a document that has one.
///
/// # Errors
///
/// OpenSearch's for a missing field or shape, a bad one, and an unknown parameter.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    parse_on("geo_shape", Surface::Globe, body)
}

/// Parses `xy_shape`, which is the same on a flat map, but for the `strategy`.
///
/// # Errors
///
/// As [`parse`].
pub fn parse_plane(body: &Node) -> Result<Query, IndexError> {
    parse_on("xy_shape", Surface::Plane, body)
}

fn parse_on(name: &str, on: Surface, body: &Node) -> Result<Query, IndexError> {
    // OpenSearch scores a match 0 unless the query says otherwise.
    let (mut weight, mut ignore_unmapped) = (0.0, false);
    let mut field = None;
    for param in object(name, body)? {
        match (param.name.as_str(), &param.value.kind) {
            (_, Kind::Object(params)) => {
                if field.is_some() {
                    return Err(IndexError::parsing(
                        format!("point specified twice. [{}]", param.name),
                        param.value.pos,
                    ));
                }
                field = Some((&param.name, wanted(params, on)?));
            }
            ("boost", _) => weight = boost(name, &param.value)?,
            ("ignore_unmapped", _) => ignore_unmapped = flag(&param.value)?,
            ("_name", _) => {}
            _ => return Err(refused(param)),
        }
    }
    let Some((field, wanted)) = field else {
        return Err(IndexError::illegal_argument("fieldName is required"));
    };
    Ok(Query::Shape(ShapeQuery {
        field: field.clone(),
        wanted: wanted?,
        boost: weight,
        on,
        ignore_unmapped,
    }))
}

/// What the parameters of the field ask for; the inner error is one that comes after those of the other parameters.
fn wanted(params: &[Field], on: Surface) -> Result<Result<Wanted, IndexError>, IndexError> {
    let mut shape = None;
    let mut relation = Relation::default();
    let mut is_term = false;
    for param in params {
        match param.name.as_str() {
            "shape" if matches!(param.value.kind, Kind::Null) => {}
            "shape" => shape = shape::read_query(&param.value.to_value())?,
            "relation" => {
                let given = text(&param.value.to_value());
                relation = Relation::named(&given).ok_or_else(|| {
                    IndexError::parsing(
                        format!("Unknown shape operation [{given} ]"),
                        param.value.pos,
                    )
                })?;
            }
            "strategy" if on == Surface::Globe => {
                let given = text(&param.value.to_value());
                is_term = match given.as_str() {
                    "term" => true,
                    "recursive" => false,
                    _ => {
                        return Err(IndexError::parsing(
                            format!("Unknown strategy [{given} ]"),
                            param.value.pos,
                        ));
                    }
                };
            }
            indexed::PARAM if indexed::is_given(params) => {}
            indexed::PARAM => {
                if let Some(found) = indexed::given(&param.value)? {
                    shape = Some(found);
                }
            }
            _ => return Err(refused(param)),
        }
    }
    let Some(shape) = shape else {
        return Ok(Err(IndexError::illegal_argument(
            "either shape or indexedShapeId is required",
        )));
    };
    Ok(if is_term && relation != Relation::Intersects {
        Err(IndexError::illegal_argument(format!(
            "strategy [term] only supports relation [intersects] found relation [{}]",
            relation.name()
        )))
    } else {
        Ok(Wanted::Shape(Arc::new(shape), relation))
    })
}
