//! What the multi-fields of a field index of its value (ADR 0204).

use std::borrow::Cow;

use serde_json::Value;

use super::{Indexed, walk::read_points};
use crate::{completion, geo, mapping::FieldType};

/// The value that the multi-fields of `field`, a type other than `text`, read for its `value`: the same one, but for the
/// geohash of a point and the texts of a `completion` field; `None` when they read nothing, as for a shape.
#[must_use]
pub(crate) fn seen<'a>(field: &FieldType, value: &'a Value) -> Option<Cow<'a, Value>> {
    let texts = match field {
        FieldType::GeoShape(_)
        | FieldType::XyPoint
        | FieldType::XyShape(_)
        | FieldType::RankFeatures
        | FieldType::SparseVector
        | FieldType::Percolator => return None,
        FieldType::GeoPoint => {
            let mut points = Vec::new();
            if !read_points(field, value, &mut points) {
                return None;
            }
            let hashes = points.iter().filter_map(geohash);
            let hashes: Vec<String> = hashes.collect();
            if hashes.len() > 1 {
                // One text, as OpenSearch writes a list of points.
                return Some(Cow::Owned(format!("[{}]", hashes.join(",")).into()));
            }
            hashes
        }
        FieldType::Completion(field) => completion::texts(field, value),
        _ => return Some(Cow::Borrowed(value)),
    };
    Some(Cow::Owned(texts.into()))
}

fn geohash(point: &Indexed) -> Option<String> {
    match point {
        Indexed::Keyword(text) => {
            geo::Point::from_indexed(text).map(|point| geo::hash::of(point, geo::hash::LONGEST))
        }
        _ => None,
    }
}
