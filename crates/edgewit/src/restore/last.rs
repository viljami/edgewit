//! The settings that a copied index gets last: its blocks and its ingest pipelines (ADR 0150, ADR 0151). A restore or a
//! resize writes documents as a client does, so a block would refuse them and a pipeline would change them.

use edgewit_core::{
    engine::Engine,
    error::IndexError,
    settings::{IndexSettings, Update},
};
use serde_json::{Map, Value, json};

/// The read block, by which a resize hides an index that has only a part of its documents.
pub(crate) const READ: &str = "index.blocks.read";

const LAST: [&str; 3] = ["blocks", "default_pipeline", "final_pipeline"];

/// Whether the setting `key`, flat or the first part of a nested one, waits until the documents are in.
fn waits(key: &str) -> bool {
    let key = key.strip_prefix("index.").unwrap_or(key);
    LAST.contains(&key.split('.').next().unwrap_or_default())
}

/// Takes these settings out of the create body `body`, as a `PUT /{index}/_settings` body.
pub(crate) fn take(body: &mut Value) -> Map<String, Value> {
    let settings = match body["settings"].get("index") {
        Some(_) => &mut body["settings"]["index"],
        None => &mut body["settings"],
    };
    let Some(settings) = settings.as_object_mut() else {
        return Map::new();
    };
    let (held, kept) = std::mem::take(settings)
        .into_iter()
        .partition(|(key, _)| waits(key));
    *settings = kept;
    held
}

/// Whether an index has one of them.
pub(super) fn any(settings: &IndexSettings) -> bool {
    settings.blocks.any()
        || settings.default_pipeline.is_some()
        || settings.final_pipeline.is_some()
}

/// `held` with the read block of a resize lifted, unless it has one itself.
pub(crate) fn opened(mut held: Map<String, Value>) -> Map<String, Value> {
    held.entry(READ).or_insert(Value::Null);
    held
}

/// Gives index `name` the settings `held`: through the manager in a cluster, here otherwise.
///
/// # Errors
///
/// The settings are refused, or cannot be stored.
pub(crate) fn put(
    engine: &Engine,
    name: &str,
    held: &Map<String, Value>,
) -> Result<(), IndexError> {
    if held.is_empty() {
        return Ok(());
    }
    let body = json!(held).to_string().into_bytes();
    if let Some(peers) = engine.peers() {
        return peers.put_settings(name, body);
    }
    let update = Update::from_body(&body)?;
    crate::settings::change(engine, name, &update, |_, _| ()).map(|_| ())
}

#[cfg(test)]
mod tests;
