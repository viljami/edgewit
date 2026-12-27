//! Checks the shapes of `geo_shape` and `xy_shape` fields, and the points of `xy_point` ones (ADR 0199, 0298).

use serde_json::Value;

use super::Walk;
use crate::{
    error::{ErrorKind, IndexError},
    geo::shape::{self, Geometry, Surface, pieces::Indexable, plane::point},
    mapping::{FieldType, ShapeField},
};

impl Walk<'_> {
    /// Checks the one shape `value` of the field at `full`.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a value that is no shape, and for the second of an object: its doc values hold one.
    pub(super) fn shape(
        &self,
        (kind, field): (&FieldType, &ShapeField),
        full: &str,
        value: &Value,
    ) -> Result<(), IndexError> {
        let on_globe = matches!(kind, FieldType::GeoShape(_));
        let on = if on_globe {
            Surface::Globe
        } else {
            Surface::Plane
        };
        let how = field.reading(on);
        let read = shape::read(value, how).and_then(|shape| Indexable::on(&shape, how));
        if let Err(cause) = read {
            if self.mappings.skips_malformed(full) {
                return Ok(());
            }
            let error = IndexError::mapper_parsing(format!(
                "failed to parse field [{full}] of type [{}]",
                kind.name()
            ));
            // Of these causes, only a parse error is the root cause.
            return Err(if value.is_object() || value.is_string() {
                error.with_caused_by(cause)
            } else {
                error.rooted_in(cause)
            });
        }
        if on_globe
            && self.mappings.has_doc_values(full)
            && !self.single.borrow_mut().insert(full.to_owned())
        {
            return Err(IndexError::illegal_argument(format!(
                "DocValuesField \"{full}\" appears more than once in this document (only one value is allowed per \
                 field)"
            )));
        }
        Ok(())
    }

    /// Checks the one point `value` of the `xy_point` field at `full`.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a value that is no point.
    pub(super) fn flat_point(&self, full: &str, value: &Value) -> Result<(), IndexError> {
        let place = point::read(value, self.mappings.skips_heights(full));
        let read = place.and_then(|place| Indexable::on_plane(&Geometry::Point(place)));
        read.map(drop).map_err(|cause| no_flat_point(full, cause))
    }

    /// The answer to an empty list for the `xy_point` field at `full`.
    pub(super) fn no_flat_point(&self, full: &str) -> Result<(), IndexError> {
        if self.mappings.skips_malformed(full) {
            return Ok(());
        }
        let cause = IndexError::illegal_argument("XYPoint cannot be empty");
        Err(no_flat_point(full, cause))
    }

    /// Runs `check` on an object of a `nested` field, which is a document of its own.
    pub(super) fn apart(
        &self,
        check: impl FnOnce() -> Result<(), IndexError>,
    ) -> Result<(), IndexError> {
        let outside = self.single.take();
        let checked = check();
        self.single.replace(outside);
        checked
    }
}

fn no_flat_point(full: &str, cause: IndexError) -> IndexError {
    let error =
        IndexError::mapper_parsing(format!("failed to parse field [{full}] of type [xy_point]"));
    // A plain Java exception never becomes the root cause.
    if cause.kind == ErrorKind::ParseException {
        error.rooted_in(cause)
    } else {
        error.with_caused_by(cause)
    }
}

#[cfg(test)]
mod tests;
