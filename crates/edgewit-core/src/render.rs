//! An index as OpenSearch's `GET /{index}` shows it (ADR 0005), shared by every GET-like route.

use serde_json::{Value, json};

use crate::catalog::IndexMeta;

/// What OpenSearch 3.10.1 reports as `index.version.created`; not stored, since it never varies (ADR 0005).
const VERSION_CREATED: &str = "137317927";

/// The value under the index's name in the `GET /{index}` body. Settings are strings, as OpenSearch renders them.
///
/// Until T-52 and T-53 read the create body, every index has OpenSearch's default replicas and no fields, with
/// spec §4's default `dynamic: strict` shown explicitly.
#[must_use]
pub fn index(meta: &IndexMeta) -> Value {
    json!({
        "aliases": {},
        "mappings": { "dynamic": "strict" },
        "settings": {
            "index": {
                "creation_date": meta.creation_date.to_string(),
                "number_of_replicas": "1",
                "number_of_shards": "1",
                "provided_name": meta.name,
                "replication": { "type": "DOCUMENT" },
                "uuid": meta.uuid,
                "version": { "created": VERSION_CREATED },
            }
        }
    })
}
