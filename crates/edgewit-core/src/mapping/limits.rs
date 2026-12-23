//! How large an index's mappings may grow (ADR 0109): the index settings `index.mapping.*.limit` ([`Limits`]), checked
//! whenever mappings are given or change, never on mappings that are already there.
//! <https://docs.opensearch.org/3.10/mappings/mapping-explosion/>

use super::{FieldType, MappingUpdate, Mappings, Properties};
use crate::{catalog::IndexMeta, error::IndexError, settings::Limits};

/// OpenSearch's own metadata fields with the longest names, in the order it reports them: no mappings fit a
/// `field_name_length.limit` shorter than these.
const METADATA_FIELDS: [&str; 4] = [
    "_routing",
    "_doc_count",
    "_nested_path",
    "_data_stream_timestamp",
];

/// What a walk over the fields finds.
#[derive(Debug, Default)]
struct Size {
    /// Fields, objects and multi-fields.
    fields: u64,
    /// The levels of the deepest object, with one for the fields it may hold.
    depth: u64,
    /// The path of the first object whose fields are past the depth limit.
    too_deep: Option<String>,
    longest_name: String,
}

impl Mappings {
    /// Refuses mappings that are larger than `limits` allow, or that have an alias of no field.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for the first limit passed: the number of fields, their depth, the
    /// length of a name, or the number of `nested` fields; then those of [`Mappings::check_aliases`].
    pub fn check_limits(&self, limits: &Limits) -> Result<(), IndexError> {
        let size = self.size(limits.depth());
        if size.fields > limits.total_fields() {
            return exceeded(format!(
                "Limit of total fields [{}] has been exceeded",
                limits.total_fields()
            ));
        }
        if let Some(object) = size.too_deep {
            return exceeded(format!(
                "Limit of mapping depth [{}] has been exceeded due to object field [{object}]",
                limits.depth()
            ));
        }
        let longest = limits.field_name_length();
        if let Some(name) = std::iter::once(size.longest_name.as_str())
            .chain(METADATA_FIELDS)
            .find(|name| java_length(name) > longest)
        {
            return exceeded(format!(
                "Field name [{name}] is longer than the limit of [{longest}] characters"
            ));
        }
        if self.nested_fields() > limits.nested_fields() {
            return exceeded(format!(
                "Limit of nested fields [{}] has been exceeded",
                limits.nested_fields()
            ));
        }
        self.check_aliases()
    }

    /// The settings, by their `index.` names, that must be raised for these mappings to fit `limits`: mappings that
    /// exist somewhere else, such as in a snapshot, may be larger than a new index's may be.
    #[must_use]
    pub fn raised_limits(&self, limits: &Limits) -> Vec<(&'static str, u64)> {
        let size = self.size(limits.depth());
        [
            (
                "index.mapping.total_fields.limit",
                size.fields,
                limits.total_fields(),
            ),
            ("index.mapping.depth.limit", size.depth, limits.depth()),
            (
                "index.mapping.nested_fields.limit",
                self.nested_fields(),
                limits.nested_fields(),
            ),
            (
                "index.mapping.field_name_length.limit",
                java_length(&size.longest_name),
                limits.field_name_length(),
            ),
        ]
        .into_iter()
        .filter(|(_, needed, limit)| needed > limit)
        .map(|(name, needed, _)| (name, needed))
        .collect()
    }

    fn nested_fields(&self) -> u64 {
        let nested = self.options.keys().filter(|path| self.is_nested(path));
        nested.count() as u64
    }

    fn size(&self, depth_limit: u64) -> Size {
        let mut size = Size::default();
        size.add(&self.properties, "", 1, depth_limit);
        size
    }
}

impl Size {
    /// Adds the fields `properties` of the object at `path` (empty for the root), which are on level `level`.
    fn add(&mut self, properties: &Properties, path: &str, level: u64, depth_limit: u64) {
        self.depth = self.depth.max(level);
        for (name, field) in properties {
            self.fields += 1;
            if java_length(name) > java_length(&self.longest_name) {
                self.longest_name.clone_from(name);
            }
            match field {
                FieldType::Object(inner) => {
                    let path = super::dynamic::join(path, name);
                    if level + 1 > depth_limit {
                        self.too_deep.get_or_insert_with(|| path.clone());
                    }
                    self.add(inner, &path, level + 1, depth_limit);
                }
                // Multi-fields count, but are on their field's own level.
                field if field.fields().is_empty() => {}
                field => self.add(field.fields(), path, level, depth_limit),
            }
        }
    }
}

impl IndexMeta {
    /// Merges `update` into the mappings, within the index's limits. On an error the mappings may be partly changed.
    /// A follower index takes what its leader has, whatever its own limits (ADR 0087).
    ///
    /// # Errors
    ///
    /// Those of [`Mappings::merge`] and [`Mappings::check_limits`].
    pub fn merge_mappings(&mut self, update: &MappingUpdate) -> Result<(), IndexError> {
        self.mappings.merge(update)?;
        self.check_mapping_limits()
    }

    /// Refuses mappings that are larger than the index's limits allow, unless the index is a follower.
    ///
    /// # Errors
    ///
    /// Those of [`Mappings::check_limits`].
    pub fn check_mapping_limits(&self) -> Result<(), IndexError> {
        if self.settings.follower_of.is_some() {
            return Ok(());
        }
        self.mappings.check_limits(&self.settings.limits)
    }
}

/// A name's length as Java counts it.
fn java_length(name: &str) -> u64 {
    name.encode_utf16().count() as u64
}

fn exceeded(reason: String) -> Result<(), IndexError> {
    Err(IndexError::illegal_argument(reason))
}

#[cfg(test)]
mod tests;
