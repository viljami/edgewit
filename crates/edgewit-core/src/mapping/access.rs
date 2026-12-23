//! What a field's mapping parameters allow (ADR 0112): `index: false` and `doc_values: false` decide how it can be
//! searched, sorted and aggregated, and `ignore_above` which of its values are indexed at all.

use serde_json::Value;

use super::{MappingUpdate, Mappings};
use crate::{error::IndexError, fields};

impl Mappings {
    /// Whether the field at `path` is indexed: `true` unless its mapping says `index: false`.
    #[must_use]
    pub fn is_indexed(&self, path: &str) -> bool {
        !self.follows_options || !is_off(self.options.get(path), "index")
    }

    /// Whether the field at `path` has doc values: `true` unless its mapping says `doc_values: false`; `_routing` has
    /// none.
    #[must_use]
    pub fn has_doc_values(&self, path: &str) -> bool {
        path != fields::ROUTING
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

    /// The fields `update` maps that these mappings already have, which must keep their `index` and `doc_values`. One
    /// that says nothing of `ignore_above` goes back to having none.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for the first field that would change.
    pub(super) fn merge_access(&mut self, update: &MappingUpdate) -> Result<(), IndexError> {
        if !self.follows_options {
            return Ok(());
        }
        for path in fields::leaves_of(&update.properties) {
            if fields::lookup(self, &path).is_none() {
                continue;
            }
            let (current, given) = (self.options.get(&path), update.options.get(&path));
            let changed: Vec<String> = ["index", "doc_values"]
                .into_iter()
                .map(|param| (param, !is_off(current, param), !is_off(given, param)))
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
            if let Some(options) = self.options.get_mut(&path) {
                options.remove("ignore_above");
            }
        }
        Ok(())
    }
}

fn is_off(options: Option<&serde_json::Map<String, Value>>, param: &str) -> bool {
    options.and_then(|options| options.get(param)) == Some(&Value::Bool(false))
}
