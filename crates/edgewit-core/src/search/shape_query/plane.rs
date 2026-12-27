//! `xy_shape`: documents whose shapes or points on a flat map lie so to the query's (ADR 0298).
//! <https://docs.opensearch.org/3.10/query-dsl/geo-and-xy/xy/>

use tantivy::query::{BooleanQuery, Occur};

use super::{
    Compiled, Context, Geometry, Relation, Surface, failed, plane_parts, scan::ShapesQuery,
    shard_error,
};
use crate::error::IndexError;

pub(super) fn shapes(
    ctx: &Context<'_>,
    path: &str,
    shape: &Geometry,
    relation: Relation,
) -> Result<Compiled, IndexError> {
    let parts = plane_parts(shape).map_err(|cause| failed(ctx, cause))?;
    let on = Surface::Plane;
    Ok(Box::new(ShapesQuery::new(path, parts, relation, on)))
}

/// The documents with a point in `shape`; in each of the shapes of a collection.
pub(super) fn points(
    ctx: &Context<'_>,
    path: &str,
    shape: &Geometry,
    relation: Relation,
) -> Result<Compiled, IndexError> {
    if relation != Relation::Intersects {
        let relation = relation.name().to_uppercase();
        return Err(shard_error(
            ctx,
            format!("[{relation}] query relation not supported for Field [{path}]"),
        ));
    }
    let unsupported = match shape {
        Geometry::Point(_) => "POINT",
        Geometry::MultiPoint(_) => "MULTIPOINT",
        Geometry::Line(_) => "LINESTRING",
        Geometry::MultiLine(_) => "MULTILINESTRING",
        Geometry::Collection(inner) => {
            let each = inner
                .iter()
                .map(|shape| Ok((Occur::Must, points(ctx, path, shape, relation)?)));
            let each = each.collect::<Result<Vec<_>, IndexError>>()?;
            return Ok(Box::new(BooleanQuery::new(each)));
        }
        _ => return shapes(ctx, path, shape, relation),
    };
    Err(shard_error(
        ctx,
        format!("Field [{path}] found an unsupported shape [{unsupported}]"),
    ))
}
