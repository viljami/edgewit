//! An index as OpenSearch's `GET /{index}` shows it (ADR 0005), shared by every GET-like route.

use serde_json::{Value, json};

use crate::catalog::IndexMeta;

/// What OpenSearch 3.10.1 reports as `index.version.created`; not stored, since it never varies (ADR 0005).
const VERSION_CREATED: &str = "137317927";

/// The value under the index's name in the `GET /{index}` body. Settings are strings, as OpenSearch renders them;
/// `refresh_interval` only when the create body gave it. Until T-53 reads mappings, spec §4's default
/// `dynamic: strict` is shown explicitly.
#[must_use]
pub fn index(meta: &IndexMeta) -> Value {
    let mut settings = json!({
        "creation_date": meta.creation_date.to_string(),
        "number_of_replicas": meta.settings.number_of_replicas.to_string(),
        "number_of_shards": "1",
        "provided_name": meta.name,
        "replication": { "type": "DOCUMENT" },
        "uuid": meta.uuid,
        "version": { "created": VERSION_CREATED },
    });
    if let Some(interval) = &meta.settings.refresh_interval {
        settings["refresh_interval"] = interval.as_str().into();
    }
    json!({
        "aliases": {},
        "mappings": { "dynamic": "strict" },
        "settings": { "index": settings }
    })
}
