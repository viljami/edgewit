//! The index settings that limit how large one request may make things: a query's values and regular expressions, the
//! index's mappings, and one document's objects (ADR 0106, 0109).
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>
//! <https://docs.opensearch.org/3.10/mappings/mapping-explosion/>

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::whole;
use crate::{analysis::differences::Differences, error::IndexError};

/// The most values one `terms` query may have.
const MAX_TERMS_COUNT: &str = "index.max_terms_count";
/// The longest regular expression a query may have, in characters.
const MAX_REGEX_LENGTH: &str = "index.max_regex_length";
/// The most that `max_gram` and `min_gram` of an `ngram` tokenizer or filter may differ.
const MAX_NGRAM_DIFF: &str = "index.max_ngram_diff";
/// The most that `max_shingle_size` and `min_shingle_size` of a `shingle` filter may differ.
const MAX_SHINGLE_DIFF: &str = "index.max_shingle_diff";
const TOTAL_FIELDS: &str = "index.mapping.total_fields.limit";
const DEPTH: &str = "index.mapping.depth.limit";
const NESTED_FIELDS: &str = "index.mapping.nested_fields.limit";
const NESTED_OBJECTS: &str = "index.mapping.nested_objects.limit";
const FIELD_NAME_LENGTH: &str = "index.mapping.field_name_length.limit";

/// OpenSearch's ceiling for [`DEPTH`], and the Java system property that raises it there.
const DEPTH_CEILING: (u64, &str) = (1000, "opensearch.xcontent.depth.max");
/// OpenSearch's ceiling for [`FIELD_NAME_LENGTH`], likewise.
const NAME_CEILING: (u64, &str) = (50_000, "opensearch.xcontent.name.length.max");

/// The limits an index was given; one that is `None` has OpenSearch's default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_terms_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_regex_length: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_ngram_diff: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_shingle_diff: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_total_fields: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_depth: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_nested_fields: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_nested_objects: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_field_name_length: Option<u64>,
}

impl Limits {
    /// The most values one `terms` query may have.
    #[must_use]
    pub fn max_terms(&self) -> usize {
        size(self.max_terms_count.unwrap_or(65_536))
    }

    /// The longest regular expression a query may have.
    #[must_use]
    pub fn max_regex(&self) -> usize {
        size(self.max_regex_length.unwrap_or(1000))
    }

    /// How far apart the lengths of ngrams and of shingles may be.
    #[must_use]
    pub fn differences(&self) -> Differences {
        Differences {
            ngrams: self.max_ngram_diff,
            shingles: self.max_shingle_diff,
        }
    }

    /// The most fields the mappings may have: objects and multi-fields count too.
    #[must_use]
    pub fn total_fields(&self) -> u64 {
        self.mapping_total_fields.unwrap_or(1000)
    }

    /// How many levels deep the mappings may go; a field at the root is on the first.
    #[must_use]
    pub fn depth(&self) -> u64 {
        self.mapping_depth.unwrap_or(20)
    }

    /// The most `nested` fields the mappings may have.
    #[must_use]
    pub fn nested_fields(&self) -> u64 {
        self.mapping_nested_fields.unwrap_or(50)
    }

    /// The most objects one document may have in its `nested` fields.
    #[must_use]
    pub fn nested_objects(&self) -> u64 {
        self.mapping_nested_objects.unwrap_or(10_000)
    }

    /// The longest name one field may have, without its parents' names.
    #[must_use]
    pub fn field_name_length(&self) -> u64 {
        self.mapping_field_name_length.unwrap_or(NAME_CEILING.0)
    }

    /// Sets the limit `key` to `value`, or back to its default for `None`; `false` when `key` is not a limit.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a value that is not a whole number in the setting's range.
    pub(super) fn set(&mut self, key: &str, value: Option<&str>) -> Result<bool, IndexError> {
        let (limit, min, ceiling) = match key {
            MAX_TERMS_COUNT => (&mut self.max_terms_count, 1, None),
            MAX_REGEX_LENGTH => (&mut self.max_regex_length, 1, None),
            MAX_NGRAM_DIFF => (&mut self.max_ngram_diff, 0, None),
            MAX_SHINGLE_DIFF => (&mut self.max_shingle_diff, 0, None),
            TOTAL_FIELDS => (&mut self.mapping_total_fields, 0, None),
            DEPTH => (&mut self.mapping_depth, 1, Some(DEPTH_CEILING)),
            NESTED_FIELDS => (&mut self.mapping_nested_fields, 0, None),
            NESTED_OBJECTS => (&mut self.mapping_nested_objects, 0, None),
            FIELD_NAME_LENGTH => (&mut self.mapping_field_name_length, 1, Some(NAME_CEILING)),
            _ => return Ok(false),
        };
        *limit = value
            .map(|value| {
                // The mapping limits are 64-bit in OpenSearch, the others 32-bit.
                let parsed = match key {
                    MAX_TERMS_COUNT | MAX_REGEX_LENGTH | MAX_NGRAM_DIFF | MAX_SHINGLE_DIFF => whole::<i32, u64>(key, value, min)?,
                    _ => whole::<i64, u64>(key, value, min)?,
                };
                match ceiling {
                    Some((ceiling, property)) if parsed > ceiling => {
                        Err(IndexError::illegal_argument(format!(
                            "The provided value {parsed} of the index setting '{key}' exceeds per-JVM configured limit \
                             of {ceiling}. Please change the setting value or increase per-JVM limit using \
                             '{property}' system property."
                        )))
                    }
                    _ => Ok(parsed),
                }
            })
            .transpose()?;
        Ok(true)
    }

    /// Adds the limits the index was given to its `settings.index`, as `GET` shows them.
    pub(crate) fn render(&self, settings: &mut Value) {
        for (name, limit) in [
            ("max_terms_count", self.max_terms_count),
            ("max_regex_length", self.max_regex_length),
            ("max_ngram_diff", self.max_ngram_diff),
            ("max_shingle_diff", self.max_shingle_diff),
        ] {
            if let Some(limit) = limit {
                settings[name] = limit.to_string().into();
            }
        }
        for (name, limit) in [
            ("total_fields", self.mapping_total_fields),
            ("depth", self.mapping_depth),
            ("nested_fields", self.mapping_nested_fields),
            ("nested_objects", self.mapping_nested_objects),
            ("field_name_length", self.mapping_field_name_length),
        ] {
            if let Some(limit) = limit {
                settings["mapping"][name] = json!({ "limit": limit.to_string() });
            }
        }
    }
}

fn size(limit: u64) -> usize {
    usize::try_from(limit).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests;
