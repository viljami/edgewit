//! The index blocks of a restored index (ADR 0150). Its documents are written like any other, so the blocks come after
//! them.

use edgewit_core::{engine::Engine, error::IndexError, settings::Update};
use serde_json::{Map, Value};

/// Takes the `blocks` settings out of the create body `body`, as a `PUT /{index}/_settings` body; `None` without any.
pub(super) fn take(body: &mut Value) -> Option<Value> {
    let settings = body["settings"]["index"].as_object_mut()?;
    let (blocks, kept): (Map<_, _>, Map<_, _>) = std::mem::take(settings)
        .into_iter()
        .partition(|(key, _)| key == "blocks" || key.starts_with("blocks."));
    *settings = kept;
    (!blocks.is_empty()).then(|| blocks.into())
}

/// Turns the blocks `body` names on in index `name`: through the manager in a cluster, here otherwise.
///
/// # Errors
///
/// The settings are refused, or cannot be stored.
pub(super) fn put(engine: &Engine, name: &str, body: &Value) -> Result<(), IndexError> {
    let body = body.to_string().into_bytes();
    if let Some(peers) = engine.peers() {
        return peers.put_settings(name, body);
    }
    let update = Update::from_body(&body)?;
    crate::settings::change(engine, name, &update, |_, _| ()).map(|_| ())
}

#[cfg(test)]
mod tests;
