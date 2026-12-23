//! What a field's mapping parameters allow (ADR 0112): `index: false` and `doc_values: false` decide how it can be
//! searched, sorted and aggregated, and `ignore_above` which of its values are indexed at all.

use serde_json::Value;

use super::{MappingUpdate, Mappings, malformed, normalizer};
use crate::{error::IndexError, fields};

impl Mappings {
    /// Whether the field at `path` is indexed: `true` unless its mapping says `index: false`.
    #[must_use]
    pub fn is_indexed(&self, path: &str) -> bool {
        !self.follows_options || !is_off(self.options.get(path), "index")
    }

    /// Whether the field at `path` has doc values: `true` unless its mapping says `doc_values: false`; a metadata
    /// field has none.
    #[must_use]
    pub fn has_doc_values(&self, path: &str) -> bool {
        fields::metadata(path).is_none()
            && (!self.follows_options || !is_off(self.options.get(path), "doc_values"))
    }

    /// Whether the `keyword` field at `path` leaves `text` out: it is longer than `ignore_above`, as Java counts it.
    #[must_use]
    pub fn ignores(&self, path: &str, text: &str) -> bool {
        let limit = || {
            self.options
                .get(path)?
                .get("ignore_above")
                .and_then(Value::as_u64)
        };
        self.follows_options
            && limit().is_some_and(|limit| text.encode_utf16().count() as u64 > limit)
    }

    /// The fields `update` maps that these mappings already have, which must keep their `index`, `doc_values` and
    /// `normalizer`. One that says nothing of `ignore_above`, `ignore_malformed` or `split_queries_on_whitespace` goes back to
    /// having none.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for the first field that would change.
    pub(super) fn merge_access(&mut self, update: &MappingUpdate) -> Result<(), IndexError> {
        for path in fields::leaves_of(&update.properties) {
            let Some(field) = fields::lookup_in(&self.properties, &path) else {
                continue;
            };
            let mut fixed: Vec<(&str, String, String)> = Vec::new();
            if self.follows_options {
                let (current, given) = (self.options.get(&path), update.options.get(&path));
                fixed.extend(["index", "doc_values"].map(|param| {
                    let is_on = |options| (!is_off(options, param)).to_string();
                    (param, is_on(current), is_on(given))
                }));
            }
            if fields::lookup_in(&update.properties, &path) == Some(field) {
                let name = |options| normalizer::name_of(options, &path).to_owned();
                fixed.push(("normalizer", name(&self.options), name(&update.options)));
            }
            let changed: Vec<String> = fixed
                .into_iter()
                .filter(|(_, from, to)| from != to)
                .map(|(param, from, to)| {
                    format!("\n\tCannot update parameter [{param}] from [{from}] to [{to}]")
                })
                .collect();
            if !changed.is_empty() {
                return Err(IndexError::illegal_argument(format!(
                    "Mapper for [{path}] conflicts with existing mapper:{}",
                    changed.concat()
                )));
            }
            normalizer::reset(&mut self.options, &path);
            malformed::reset(&mut self.options, &path);
            if self.follows_options
                && let Some(options) = self.options.get_mut(&path)
            {
                options.remove("ignore_above");
            }
        }
        Ok(())
    }
}

fn is_off(options: Option<&serde_json::Map<String, Value>>, param: &str) -> bool {
    options.and_then(|options| options.get(param)) == Some(&Value::Bool(false))
}
