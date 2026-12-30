//! A sort by `_geo_distance` on one index.
//! <https://github.com/opensearch-project/OpenSearch/blob/3.10.1/server/src/main/java/org/opensearch/search/sort/GeoDistanceSortBuilder.java>

use super::{Key, SortField, SortKind, nested, resolve::On};
use crate::{
    aggs::render::java_double,
    error::IndexError,
    fields,
    geo::Point,
    mapping::FieldType,
    search::request::{Away, SortMode, SortSpec, Validation},
};

/// The entry `spec`, which measures from `away`. A document without a place is infinitely far, in either order.
pub(super) fn field(on: &On, spec: &SortSpec, away: &Away) -> Result<SortField, IndexError> {
    let mappings = on.mappings;
    let path = spec.field.as_str();
    let is_mapped = match fields::with_doc_values(mappings, path)? {
        Some(FieldType::GeoPoint) => true,
        None | Some(FieldType::Object(_)) if away.ignore_unmapped => false,
        None | Some(FieldType::Object(_)) => {
            return Err(IndexError::illegal_argument(format!(
                "failed to find mapper for [{path}] for geo distance based sort"
            )));
        }
        Some(field) => {
            let kind = fields::mapped_name(mappings, path, field);
            return Err(IndexError::illegal_argument(format!(
                "[_geo_distance] needs a field of type [geo_point], but [{path}] is of type [{kind}]"
            )));
        }
    };
    nested::check(on, spec)?;
    let mut away = away.clone();
    // Lucene has a sort of its own for the nearest place in metres. It knows no plane, and refuses any other point.
    let is_nearest = away.from.len() == 1
        && away.unit.to_bits() == 1.0_f64.to_bits()
        && !spec.descending
        && spec.mode.is_none_or(|mode| mode == SortMode::Min);
    away.is_plane &= !is_nearest;
    for point in &mut away.from {
        match (out_of_range(point), away.validation) {
            (_, Validation::Coerce) => *point = point.wrapped(),
            (Some((name, degrees, _)), Validation::Strict) => {
                return Err(IndexError::parse(format!(
                    "illegal {name} value [{}] for [GeoDistanceSort] for field [{path}].",
                    java_double(degrees)
                )));
            }
            (Some((name, degrees, end)), Validation::IgnoreMalformed) if is_nearest => {
                return Err(IndexError::illegal_argument(format!(
                    "invalid {name} {}; must be between -{end} and {end}",
                    java_double(degrees)
                )));
            }
            _ => {}
        }
    }
    Ok(SortField {
        spec: SortSpec {
            field: mappings.target(path).into_owned(),
            away: Some(away),
            ..spec.clone()
        },
        kind: SortKind::Distance,
        missing: Key::Double(f64::INFINITY),
        dates: None,
        is_mapped: is_mapped && on.has(spec, path),
        picked: None,
        script: None,
        masks: None,
    })
}

/// The coordinate of `point` that is out of range, its degrees, and where the range ends.
fn out_of_range(point: &Point) -> Option<(&'static str, f64, &'static str)> {
    if !(-90.0..=90.0).contains(&point.lat) {
        Some(("latitude", point.lat, "90.0"))
    } else if !(-180.0..=180.0).contains(&point.lon) {
        Some(("longitude", point.lon, "180.0"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
