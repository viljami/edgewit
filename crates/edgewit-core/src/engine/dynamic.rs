//! `dynamic: true` on the write path (ADR 0026): a document's new fields are mapped before it is written, on the
//! cluster manager when there is a cluster, so every node indexes them alike.

use serde_json::{Map, Value};

use super::Engine;
use crate::{catalog::IndexMeta, document, error::IndexError};

impl Engine {
    /// Maps the fields `document` (with id `id`) adds to `meta` under `dynamic: true`, and returns the index as it
    /// is then, or `None` when the document adds nothing. As in OpenSearch, nothing is mapped for a document the new
    /// mappings refuse, such as `"Infinity"` in a field numeric detection made a `float`.
    ///
    /// # Errors
    ///
    /// The document's refusal under the new mappings, or the mapping update's failure: a field another write mapped
    /// first with another type, or a cluster that did not accept it.
    pub fn map_dynamic(
        &self,
        meta: &IndexMeta,
        id: &str,
        document: &Map<String, Value>,
    ) -> Result<Option<IndexMeta>, IndexError> {
        let Some(update) = meta.mappings.dynamic_fields(document)? else {
            return Ok(None);
        };
        let mut mapped = meta.mappings.clone();
        mapped.merge(&update)?;
        document::check(&mapped, id, document)?;
        if let Some(peers) = self.peers() {
            peers
                .put_mapping(&meta.name, update.render().to_string().into_bytes())
                .map_err(IndexError::illegal_argument)?;
        } else {
            self.catalog()
                .update(std::slice::from_ref(&meta.name), |meta| {
                    meta.mappings.merge(&update)
                })?;
        }
        self.index(&meta.name).map(Some)
    }
}
