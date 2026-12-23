//! `geo_shape` and `geo_polygon` (ADR 0199): documents whose shapes lie so to the query's, or whose points are in it.
//! <https://docs.opensearch.org/3.10/query-dsl/geo-and-xy/geoshape/>
//! <https://docs.opensearch.org/3.10/query-dsl/geo-and-xy/geopolygon/>

use std::sync::Arc;

use tantivy::query::{BooleanQuery, ConstScoreQuery, EmptyQuery, Occur};

use super::{
    column::{ColumnQuery, Test},
    compile::{Compiled, Context, shard_error},
};
use crate::{
    error::IndexError,
    fields,
    geo::{
        self, Point,
        bounds::Bounds,
        shape::{
            Geometry,
            area::Area,
            query::{Relation, boxed, parts},
        },
    },
    mapping::FieldType,
    store::FIELDS,
};

pub mod indexed;
mod parse;
mod polygon;
mod scan;

pub use parse::parse;
pub use polygon::parse as parse_polygon;

use scan::ShapesQuery;

/// A parsed `geo_shape` or `geo_polygon` query.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeQuery {
    pub field: String,
    pub wanted: Wanted,
    pub boost: f32,
    /// Whether an index without the field has no match, instead of failing the query.
    pub ignore_unmapped: bool,
}

/// What a document must have.
#[derive(Debug, Clone, PartialEq)]
pub enum Wanted {
    /// A shape that lies so to this one.
    Shape(Arc<Geometry>, Relation),
    /// A point in the polygon of these corners: `geo_polygon`.
    Corners(Arc<Vec<Point>>, Validation),
}

/// What `geo_polygon` does with corners that are out of range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Validation {
    /// Refuse them.
    #[default]
    Strict,
    IgnoreMalformed,
    /// Bring them into range.
    Coerce,
}

/// The tantivy query for `query` on this shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a field that is not mapped or of another type, and for a shape that cannot be
/// compared.
pub fn compile(ctx: &Context<'_>, query: &ShapeQuery) -> Result<Compiled, IndexError> {
    let path = &*query.field;
    let field = fields::lookup(ctx.mappings, path);
    let found: Compiled = match (&query.wanted, field) {
        (_, None) if query.ignore_unmapped => Box::new(EmptyQuery),
        (Wanted::Shape(..), None) => {
            return Err(shard_error(
                ctx,
                format!("failed to find type for field [{path}]"),
            ));
        }
        (Wanted::Corners(..), None) => {
            return Err(shard_error(
                ctx,
                format!("failed to find geo_point field [{path}]"),
            ));
        }
        (Wanted::Shape(shape, relation), Some(FieldType::GeoShape(_))) => {
            shapes(ctx, path, shape, *relation)?
        }
        (Wanted::Shape(shape, relation), Some(FieldType::GeoPoint)) => {
            if *relation != Relation::Intersects {
                return Err(shard_error(
                    ctx,
                    format!(
                        "{} query relation not supported for Field [{path}].",
                        relation.name().to_uppercase()
                    ),
                ));
            }
            points(ctx, path, shape)?
        }
        (Wanted::Shape(..), Some(other)) => {
            return Err(shard_error(
                ctx,
                format!(
                    "Field [{path}] is of unsupported type [{}] for [geo_shape] query",
                    ctx.mappings.type_name(path, other)
                ),
            ));
        }
        (Wanted::Corners(corners, validation), Some(FieldType::GeoPoint)) => {
            within(path, vec![polygon::area(ctx, corners, *validation)?])
        }
        (Wanted::Corners(..), Some(_)) => {
            return Err(shard_error(
                ctx,
                format!("field [{path}] is not a geo_point field"),
            ));
        }
    };
    Ok(Box::new(ConstScoreQuery::new(found, query.boost)))
}

/// The query for the documents whose shapes at `path` meet `shape`, that of a `geo_bounding_box` or a `geo_distance`.
#[must_use]
pub fn meeting(path: &str, shape: &geo::Shape) -> Compiled {
    let parts = match shape {
        geo::Shape::Box(Bounds {
            top,
            left,
            bottom,
            right,
        }) => {
            if left > right {
                vec![
                    boxed(*left, 180.0, *bottom, *top),
                    boxed(-180.0, *right, *bottom, *top),
                ]
            } else {
                vec![boxed(*left, *right, *bottom, *top)]
            }
        }
        geo::Shape::Circle { centre, metres } => vec![Area::Circle {
            centre: *centre,
            metres: *metres,
        }],
        geo::Shape::Areas(areas) => areas.to_vec(),
        // Those of buckets, which only points have.
        geo::Shape::Ring { .. } | geo::Shape::Cell { .. } => Vec::new(),
    };
    Box::new(ShapesQuery::new(path, parts, Relation::Intersects))
}

/// The error of OpenSearch for a query it cannot make.
fn failed(ctx: &Context<'_>, cause: IndexError) -> IndexError {
    shard_error(ctx, format!("failed to create query: {}", cause.reason)).with_caused_by(cause)
}

fn shapes(
    ctx: &Context<'_>,
    path: &str,
    shape: &Geometry,
    relation: Relation,
) -> Result<Compiled, IndexError> {
    let parts = parts(shape).map_err(|cause| failed(ctx, cause))?;
    if relation == Relation::Within && parts.iter().any(|part| matches!(part, Area::Line(_))) {
        return Err(failed(
            ctx,
            IndexError::illegal_argument(
                "LatLonShapeQuery does not support WITHIN queries with line geometries",
            ),
        ));
    }
    Ok(Box::new(ShapesQuery::new(path, parts, relation)))
}

/// The documents with a point in `shape`; in each of the shapes of a collection.
fn points(ctx: &Context<'_>, path: &str, shape: &Geometry) -> Result<Compiled, IndexError> {
    let unsupported = match shape {
        Geometry::Point(_) => "point",
        Geometry::MultiPoint(_) => "multipoint",
        Geometry::Line(_) => "linestring",
        Geometry::MultiLine(_) => "multilinestring",
        Geometry::Collection(shapes) => {
            let each = shapes
                .iter()
                .map(|shape| Ok((Occur::Must, points(ctx, path, shape)?)));
            let each = each.collect::<Result<Vec<_>, IndexError>>()?;
            return Ok(Box::new(BooleanQuery::new(each)));
        }
        _ => {
            return Ok(within(
                path,
                parts(shape).map_err(|cause| failed(ctx, cause))?,
            ));
        }
    };
    Err(shard_error(
        ctx,
        format!("Field [{path}] does not support {unsupported} queries"),
    ))
}

/// The documents with a point in one of `areas`.
fn within(path: &str, areas: Vec<Area>) -> Compiled {
    Box::new(ColumnQuery {
        root: FIELDS,
        path: path.to_owned(),
        test: Test::Geo(geo::Shape::Areas(areas.into())),
    })
}

#[cfg(test)]
mod tests;
